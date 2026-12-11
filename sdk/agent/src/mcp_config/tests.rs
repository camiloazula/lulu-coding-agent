#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

/// What the rename form saves is always a name the rule accepts.
#[test]
fn sanitize_server_id_gives_a_name_the_rule_accepts() {
    assert_eq!(sanitize_server_id("my.server"), "my-server");
    assert_eq!(sanitize_server_id("notes__local"), "notes_local");
    assert_eq!(sanitize_server_id("_a_"), "a");
    assert_eq!(sanitize_server_id("-a-b-"), "a-b");
    assert_eq!(sanitize_server_id("a_-_b"), "a_-_b");
    for raw in [
        "über",
        "a.b",
        "a__b",
        "_-_",
        "x_.__y",
        &format!("{}_{}", "a".repeat(63), "b"),
        &"ab_".repeat(40),
    ] {
        let name = sanitize_server_id(raw);
        assert_eq!(
            capabilities_core::server_name_problem(&name),
            if name.is_empty() {
                Some("the name is empty or longer than 64 characters")
            } else {
                None
            },
            "{raw:?} gave {name:?}"
        );
    }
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
    let status = |status: &str, connected: bool| McpServerStatus {
        id: "github".to_string(),
        name: "github".to_string(),
        transport: STDIO,
        trusted: true,
        connected,
        implementation: connected.then(|| "github-mcp 1.2".to_string()),
        status: status.to_string(),
        protocol_version: None,
        source: None,
        keys: Vec::new(),
        aliases: Vec::new(),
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

    assert_eq!(state.status_word(), "Error");
    assert_eq!(state.raw_error(), Some("spawn npx: not found"));

    let state = server_state("github", Some(&status("ready", true)), &cfg);
    assert_eq!((state.state, state.failed), ("connected", false));
    assert_eq!(state.detail, "github-mcp 1.2");
    assert_eq!(state.status_word(), "Connected");
    assert_eq!(state.raw_error(), None);

    let state = server_state("github", Some(&status("closed", false)), &cfg);
    assert_eq!(
        (state.state, state.detail.as_str()),
        ("not connected", "closed")
    );

    let state = server_state("github", None, &cfg);
    assert_eq!((state.state, state.failed), ("not loaded", false));
    assert_eq!(state.detail, NOT_LOADED_DETAIL);
    assert_eq!(state.describe(), "stdio · untrusted");
    assert_eq!(state.status_word(), "Not loaded");
}

#[test]
fn a_test_that_passed_counts_the_tools_and_names_the_server() {
    assert_eq!(
        test_passed(3, Some("github-mcp 1.2")),
        "Test passed: 3 tools from github-mcp 1.2."
    );
    assert_eq!(test_passed(1, None), "Test passed: 1 tool.");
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
        &labels[3..8],
        [
            "URL",
            "Bearer token",
            "Bearer token from env",
            "Headers",
            "Headers from"
        ]
    );
    assert_eq!(
        form.fields[4].kind,
        ServerFormKind::Text {
            field: Field::BearerToken,
            secret: true
        }
    );
    assert_eq!(
        form.fields[5].detail,
        "Name of an environment variable that holds the token. Set it before starting lulu from a terminal."
    );
    assert!(
        matches!(
            form.fields[3].kind,
            ServerFormKind::Text { secret: false, .. }
        ) && matches!(
            form.fields[5].kind,
            ServerFormKind::Text { secret: false, .. }
        ),
        "only the token is typed masked"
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

/// An HTTP server saved with a bearer token: the form shows the mask, never
/// the token; the mask saved back keeps it; text after the mask replaces it;
/// empty removes it.
#[test]
fn a_bearer_token_is_masked_and_kept_as_saved() {
    let (mut cfg, mut global, writer) = with_server();
    set_transport("fs", HTTP, &mut cfg, &mut global, &writer);
    let token_field = |global: &Config| {
        server_form(global, "fs")
            .unwrap()
            .fields
            .into_iter()
            .find(|field| field.label == "Bearer token")
            .unwrap()
    };
    assert_eq!(token_field(&global).value, "", "no token yet");

    let saved = save_field(
        "fs",
        Field::BearerToken,
        " coco_secret ",
        &mut cfg,
        &mut global,
        &writer,
    )
    .unwrap()
    .unwrap();
    assert_eq!(saved.message, "Saved MCP `bearer_token`.");
    assert!(!saved.message.contains("coco_secret"));
    let server = server_object(&global, "fs").unwrap();
    assert_eq!(server["bearer_token"], json!("coco_secret"));
    assert_eq!(token_field(&global).value, REDACTED_VALUE);
    assert!(token_field(&global).detail.contains(REDACTED_VALUE));

    macro_rules! save {
        ($raw:expr) => {
            save_field(
                "fs",
                Field::BearerToken,
                $raw,
                &mut cfg,
                &mut global,
                &writer,
            )
        };
    }
    assert_eq!(save!(REDACTED_VALUE), Ok(None), "the mask is as saved");
    assert_eq!(
        server_object(&global, "fs").unwrap()["bearer_token"],
        json!("coco_secret")
    );

    save!(&format!("{REDACTED_VALUE}coco_new"))
        .unwrap()
        .unwrap();
    assert_eq!(
        server_object(&global, "fs").unwrap()["bearer_token"],
        json!("coco_new"),
        "typing after the mask replaces the token"
    );

    save!("").unwrap().unwrap();
    assert!(!server_object(&global, "fs")
        .unwrap()
        .contains_key("bearer_token"));
}

#[test]
fn a_bearer_token_with_a_space_is_refused_without_repeating_it() {
    let (mut cfg, mut global, writer) = with_server();
    set_transport("fs", HTTP, &mut cfg, &mut global, &writer);
    let refusal = save_field(
        "fs",
        Field::BearerToken,
        "Bearer coco_secret",
        &mut cfg,
        &mut global,
        &writer,
    )
    .unwrap_err();
    assert_eq!(refusal, NOT_A_TOKEN);
    assert!(!refusal.contains("coco_secret"));
    assert!(!server_object(&global, "fs")
        .unwrap()
        .contains_key("bearer_token"));
}

/// A stdio server has no token to save.
#[test]
fn a_stdio_server_takes_no_bearer_token() {
    let (mut cfg, mut global, writer) = with_server();
    assert_eq!(
        save_field(
            "fs",
            Field::BearerToken,
            "x",
            &mut cfg,
            &mut global,
            &writer
        ),
        Ok(None)
    );
    assert!(!server_object(&global, "fs")
        .unwrap()
        .contains_key("bearer_token"));
    let form = server_form(&global, "fs").unwrap();
    assert!(form
        .fields
        .iter()
        .all(|field| field.label != "Bearer token"));
}

/// The env field takes a variable's name; a pasted token is refused, and is
/// not echoed.
#[test]
fn the_env_field_refuses_what_is_not_a_variable_name() {
    let (mut cfg, mut global, writer) = with_server();
    set_transport("fs", HTTP, &mut cfg, &mut global, &writer);
    for good in ["TOKEN", "_token_2", "coco_abc123"] {
        assert!(
            save_field("fs", Field::Secondary, good, &mut cfg, &mut global, &writer).is_ok(),
            "{good}"
        );
    }
    for bad in ["2TOKEN", "coco-abc", "to ken", "a.b", "tökén", "Bearer x"] {
        let refusal =
            save_field("fs", Field::Secondary, bad, &mut cfg, &mut global, &writer).unwrap_err();
        assert_eq!(refusal, NOT_A_VARIABLE, "{bad}");
        assert!(refusal.contains("Bearer token"));
        assert!(!refusal.contains(bad));
    }
    assert_eq!(
        server_object(&global, "fs").unwrap()["bearer_token_env"],
        json!("coco_abc123"),
        "a refusal leaves the saved name"
    );
    save_field("fs", Field::Secondary, "", &mut cfg, &mut global, &writer).unwrap();
    assert!(!server_object(&global, "fs")
        .unwrap()
        .contains_key("bearer_token_env"));
}

/// The config's Debug, which reaches logs and panics, never holds the token.
#[test]
fn the_configs_debug_masks_the_bearer_token() {
    let (mut cfg, mut global, writer) = with_server();
    set_transport("fs", HTTP, &mut cfg, &mut global, &writer);
    save_field(
        "fs",
        Field::BearerToken,
        "coco_do_not_print",
        &mut cfg,
        &mut global,
        &writer,
    )
    .unwrap();
    let shown = format!("{global:?}");
    assert!(shown.contains("bearer_token"), "{shown}");
    assert!(!shown.contains("coco_do_not_print"), "{shown}");
}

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
