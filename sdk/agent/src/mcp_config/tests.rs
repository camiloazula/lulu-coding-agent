use super::*;

fn temp_writer(tag: &str) -> (ConfigWriter, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "lulu-mcp-{tag}-{}-{}.yaml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    (ConfigWriter::new(path.clone()), path)
}

/// A config with the `fs` stdio server, and the writer that saves changes.
fn with_server() -> (Arc<Config>, Arc<Config>, ConfigWriter) {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let id = add_server(&mut cfg, &mut global, &writer, STDIO);
    assert_eq!(id, "stdio-server");
    save_field(&id, Field::Name, "fs", &mut cfg, &mut global, &writer).unwrap();
    (cfg, global, writer)
}

#[test]
fn parse_map_accepts_comma_separated_pairs() {
    let parsed = parse_map("A=one, B = two, nope, =skip");
    assert_eq!(parsed.get("A").and_then(Value::as_str), Some("one"));
    assert_eq!(parsed.get("B").and_then(Value::as_str), Some("two"));
    assert!(!parsed.contains_key(""));
}

#[test]
fn map_to_text_redacts_secret_like_keys() {
    let value = json!({
        "Authorization": "Bearer real-token",
        "X-Client": "lulu",
    });

    assert_eq!(
        map_to_text(Some(&value)),
        "Authorization=••••••••, X-Client=lulu"
    );
}

#[test]
fn parse_map_preserves_existing_redacted_secret_values() {
    let mut existing = Map::new();
    existing.insert(
        "Authorization".to_string(),
        Value::String("Bearer real-token".to_string()),
    );

    let parsed =
        parse_map_preserving_redacted("Authorization=••••••••, X-Client=lulu", Some(&existing));

    assert_eq!(
        parsed.get("Authorization").and_then(Value::as_str),
        Some("Bearer real-token")
    );
    assert_eq!(parsed.get("X-Client").and_then(Value::as_str), Some("lulu"));
}

#[test]
fn sanitize_server_id_keeps_safe_tool_name_chars() {
    assert_eq!(sanitize_server_id(" Slack Search! "), "Slack-Search");
    assert_eq!(sanitize_server_id("///"), "");
}

#[test]
fn with_servers_mut_materializes_global_mcp_slot() {
    let mut cfg = Config::default();
    with_servers_mut(&mut cfg, |servers| {
        servers.insert("fs".to_string(), default_server("stdio"));
    });
    assert!(server_object(&cfg, "fs").is_some());
    assert_eq!(server_transport(&cfg, "fs"), "stdio");
}

/// The change is flushed before the reload, so the documents take what the
/// write put on disk, and the claims the write acted on end.
#[test]
fn a_flushed_change_ends_the_claims_it_acted_on() {
    use config::ProviderName;

    let (writer, path) = temp_writer("settle");
    let mut seed = Config::default();
    seed.add_provider(
        ProviderName::openai(),
        config::schema::ProviderConfig::default(),
    );
    let mut global = Arc::new(seed.clone());
    let mut cfg = Arc::new(seed);
    apply_mcp_config_change(&mut cfg, &mut global, &writer, |config| {
        config.claim_key_mark(&ProviderName::openai());
    });
    assert_eq!(
        global.changed_this_session,
        config::schema::SessionChanges::default()
    );
    assert_eq!(
        cfg.changed_this_session,
        config::schema::SessionChanges::default()
    );
    drop(writer);
    std::fs::remove_file(path).ok();
}

/// A new server gets a free id per transport, with the transport's fields,
/// and turns MCP on; the second of a kind is numbered.
#[test]
fn adding_a_server_picks_a_free_id_and_enables_mcp() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    assert_eq!(server_count(&global), 0);
    assert_eq!(
        add_server(&mut cfg, &mut global, &writer, STDIO),
        "stdio-server"
    );
    assert_eq!(
        add_server(&mut cfg, &mut global, &writer, STDIO),
        "stdio-server-2"
    );
    assert_eq!(
        add_server(&mut cfg, &mut global, &writer, HTTP),
        "http-server"
    );
    assert_eq!(server_count(&global), 3);
    assert_eq!(server_count(&cfg), 3);
    assert!(global.capabilities[MCP_CAPABILITY].enabled);
    assert_eq!(server_transport(&global, "http-server"), HTTP);
    let http = server_object(&global, "http-server").unwrap();
    assert!(http.contains_key("url") && http.contains_key("headers_from"));
    assert!(!http.contains_key("command"));
    assert_eq!(
        added_notice("http-server"),
        "Added MCP server `http-server`."
    );
}

#[test]
fn deleting_a_server_removes_it_and_says_so() {
    let (mut cfg, mut global, writer) = with_server();
    let notice = delete_server("fs", &mut cfg, &mut global, &writer);
    assert_eq!(notice, "Deleted MCP server `fs`.");
    assert!(server_object(&global, "fs").is_none());
    assert_eq!(server_count(&cfg), 0);
}

/// Switching the transport keeps what is there and adds the other
/// transport's empty fields; the transport it already has changes nothing.
#[test]
fn switching_the_transport_adds_its_fields() {
    let (mut cfg, mut global, writer) = with_server();
    assert!(!set_transport("fs", STDIO, &mut cfg, &mut global, &writer));
    assert!(set_transport("fs", HTTP, &mut cfg, &mut global, &writer));
    assert_eq!(server_transport(&global, "fs"), HTTP);
    let server = server_object(&global, "fs").unwrap();
    assert!(server.contains_key("url") && server.contains_key("command"));
    assert_eq!(transport_notice(HTTP), "MCP transport set to `http`.");
}

#[test]
fn trust_flips() {
    let (mut cfg, mut global, writer) = with_server();
    assert!(!server_trusted(&global, "fs"));
    assert_eq!(
        toggle_trusted("fs", &mut cfg, &mut global, &writer),
        "Saved MCP `trusted`."
    );
    assert!(server_trusted(&global, "fs"));
    toggle_trusted("fs", &mut cfg, &mut global, &writer);
    assert!(!server_trusted(&global, "fs"));
}

/// Each typed field is saved under the key its transport names, and says
/// which.
#[test]
fn a_field_is_saved_under_its_transports_key() {
    let (mut cfg, mut global, writer) = with_server();
    let mut save = |field, raw: &str| {
        save_field("fs", field, raw, &mut cfg, &mut global, &writer)
            .unwrap()
            .unwrap()
            .message
    };
    assert_eq!(save(Field::Primary, " npx "), "Saved MCP `command`.");
    assert_eq!(save(Field::Secondary, "-y  server fs"), "Saved MCP `args`.");
    assert_eq!(save(Field::Map, "A=1, TOKEN=x"), "Saved MCP `env`.");
    assert_eq!(save(Field::MapFrom, "B=HOME"), "Saved MCP `env_from`.");
    assert_eq!(
        save(Field::StartupTimeout, "0"),
        "Saved MCP `startup_timeout_secs`."
    );
    assert_eq!(
        save(Field::ToolTimeout, "45"),
        "Saved MCP `tool_timeout_secs`."
    );
    let server = server_object(&global, "fs").unwrap();
    assert_eq!(server["command"], json!("npx"));
    assert_eq!(server["args"], json!(["-y", "server", "fs"]));
    assert_eq!(server["env"], json!({"A": "1", "TOKEN": "x"}));
    assert_eq!(server["env_from"], json!({"B": "HOME"}));
    assert_eq!(server["startup_timeout_secs"], json!(1));
    assert_eq!(server["tool_timeout_secs"], json!(45));

    assert!(set_transport("fs", HTTP, &mut cfg, &mut global, &writer));
    let mut save = |field, raw: &str| {
        save_field("fs", field, raw, &mut cfg, &mut global, &writer)
            .unwrap()
            .unwrap()
            .message
    };
    assert_eq!(save(Field::Primary, "https://x.test"), "Saved MCP `url`.");
    assert_eq!(
        save(Field::Secondary, "TOKEN_VAR"),
        "Saved MCP `bearer_token_env`."
    );
    assert_eq!(save(Field::Map, "X=1"), "Saved MCP `headers`.");
    assert_eq!(save(Field::MapFrom, "Y=Z"), "Saved MCP `headers_from`.");
    assert_eq!(save(Field::Secondary, ""), "Saved MCP `bearer_token_env`.");
    assert!(!server_object(&global, "fs")
        .unwrap()
        .contains_key("bearer_token_env"));
}

/// A secret saved back as its mask keeps the value that is there.
#[test]
fn a_secret_saved_as_its_mask_is_kept() {
    let (mut cfg, mut global, writer) = with_server();
    save_field(
        "fs",
        Field::Map,
        "API_KEY=real",
        &mut cfg,
        &mut global,
        &writer,
    )
    .unwrap();
    save_field(
        "fs",
        Field::Map,
        &format!("API_KEY={REDACTED_VALUE}, B=2"),
        &mut cfg,
        &mut global,
        &writer,
    )
    .unwrap();
    assert_eq!(
        server_object(&global, "fs").unwrap()["env"],
        json!({"API_KEY": "real", "B": "2"})
    );
}

#[test]
fn a_rename_follows_the_server_or_is_refused() {
    let (mut cfg, mut global, writer) = with_server();
    add_server(&mut cfg, &mut global, &writer, HTTP);

    let saved = save_field(
        "fs",
        Field::Name,
        " File Server ",
        &mut cfg,
        &mut global,
        &writer,
    )
    .unwrap()
    .unwrap();
    assert_eq!(saved.message, "Renamed MCP server to `File-Server`.");
    assert_eq!(saved.renamed_to.as_deref(), Some("File-Server"));
    assert!(server_object(&global, "fs").is_none());
    assert!(server_object(&global, "File-Server").is_some());

    assert_eq!(
        save_field(
            "File-Server",
            Field::Name,
            "File-Server",
            &mut cfg,
            &mut global,
            &writer
        ),
        Ok(None)
    );
    assert_eq!(
        save_field(
            "File-Server",
            Field::Name,
            "///",
            &mut cfg,
            &mut global,
            &writer
        ),
        Err("Server id cannot be empty.".to_string())
    );
    assert_eq!(
        save_field(
            "File-Server",
            Field::Name,
            "http-server",
            &mut cfg,
            &mut global,
            &writer
        ),
        Err("Server `http-server` already exists.".to_string())
    );
}

/// A server's status as the list shows it: an `error:` status is a failing
/// `error` link whose detail line is the error; a connected one names its
/// implementation; a server with no status yet is not loaded.
#[test]
fn a_servers_status_becomes_its_state() {
    let status = |status: &str, connected: bool| ServerStatus {
        id: "github".to_string(),
        transport: STDIO,
        trusted: true,
        connected,
        implementation: connected.then(|| "github-mcp 1.2".to_string()),
        status: status.to_string(),
    };
    let cfg = Config::default();

    let state = server_state(
        "github",
        Some(&status("error: spawn npx: not found", false)),
        &cfg,
    );
    assert_eq!(state.state, "error");
    assert!(state.failed);
    assert_eq!(state.detail, "error: spawn npx: not found");
    assert_eq!(state.describe(), "stdio · trusted");

    let state = server_state("github", Some(&status("ready", true)), &cfg);
    assert_eq!((state.state, state.failed), ("connected", false));
    assert_eq!(state.detail, "github-mcp 1.2");

    let state = server_state("github", Some(&status("closed", false)), &cfg);
    assert_eq!(
        (state.state, state.detail.as_str()),
        ("not connected", "closed")
    );

    let state = server_state("github", None, &cfg);
    assert_eq!((state.state, state.failed), ("not loaded", false));
    assert_eq!(state.detail, NOT_LOADED_DETAIL);
    assert_eq!(state.describe(), "stdio · untrusted");
}

#[test]
fn a_server_not_loaded_reads_its_transport_and_trust_from_the_file() {
    let (mut cfg, mut global, writer) = with_server();
    set_transport("fs", HTTP, &mut cfg, &mut global, &writer);
    toggle_trusted("fs", &mut cfg, &mut global, &writer);
    assert_eq!(
        server_state("fs", None, &global).describe(),
        "http · trusted"
    );
}

#[test]
fn the_form_lists_every_field_of_the_transport() {
    let (mut cfg, mut global, writer) = with_server();
    assert_eq!(server_form(&global, "nothing"), None);

    let form = server_form(&global, "fs").unwrap();
    assert_eq!((form.id.as_str(), form.transport), ("fs", STDIO));
    let labels: Vec<&str> = form.fields.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Name",
            "stdio",
            "HTTP",
            "Command",
            "Args",
            "Env",
            "Env from",
            "Trusted",
            "Startup timeout",
            "Tool timeout",
            "Delete this server"
        ]
    );
    assert_eq!(form.fields[0].value, "fs");
    assert_eq!(
        form.fields[1].kind,
        ServerFormKind::Transport {
            transport: STDIO,
            chosen: true
        }
    );
    assert_eq!(form.fields[1].detail, "A local program");
    assert_eq!(form.fields[2].detail, "A URL");
    assert!(matches!(
        form.fields[2].kind,
        ServerFormKind::Transport { chosen: false, .. }
    ));
    assert_eq!(
        form.fields[5].detail,
        format!("NAME=value, comma-separated; a secret shows as {REDACTED_VALUE}, kept as saved.")
    );
    assert_eq!(form.fields[7].kind, ServerFormKind::Trusted { on: false });
    assert_eq!(
        form.fields[8].kind,
        ServerFormKind::Seconds {
            field: Field::StartupTimeout,
            default: 10,
            default_words: "10 seconds".to_string()
        }
    );
    assert_eq!(
        form.fields[8].value, "10",
        "a new server holds its timeouts"
    );
    assert_eq!(
        form.fields[8].detail,
        "Seconds to wait for the server to start. Leave it empty to use the default, 10."
    );
    assert_eq!(
        form.fields[9].detail,
        "Seconds to wait for one tool call. Leave it empty to use the default, 30."
    );
    assert_eq!(
        form.fields[10].kind,
        ServerFormKind::Delete {
            asking: "Delete MCP server fs".to_string()
        }
    );

    set_transport("fs", HTTP, &mut cfg, &mut global, &writer);
    let form = server_form(&global, "fs").unwrap();
    assert_eq!(form.transport, HTTP);
    let labels: Vec<&str> = form.fields.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(
        &labels[3..7],
        ["URL", "Bearer token env", "Headers", "Headers from"]
    );
    assert!(matches!(
        form.fields[2].kind,
        ServerFormKind::Transport { chosen: true, .. }
    ));
}

/// A timeout the file does not hold shows no value, so the form says its
/// default.
#[test]
fn a_timeout_not_in_the_file_has_no_value() {
    let mut cfg = Config::default();
    with_servers_mut(&mut cfg, |servers| {
        servers.insert("bare".to_string(), json!({"command": "x"}));
    });
    let form = server_form(&cfg, "bare").unwrap();
    assert_eq!(form.fields[8].value, "");
    assert_eq!(form.fields[9].value, "");
    assert_eq!(form_title("bare"), "MCP server bare");
}
