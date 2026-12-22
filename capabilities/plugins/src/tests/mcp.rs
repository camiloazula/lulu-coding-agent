//! A plugin's mcp.json: the servers it declares, their sandbox, env and data folder.

use super::*;

// ---------------------------------------------------------------------------
// A plugin's mcp.json: the servers it declares.
// ---------------------------------------------------------------------------

use capabilities_core::{PluginMcpServers as _, PluginMcpTransport};

fn mcp_json(servers: &Value) -> String {
    json!({ "$schema": MCP_SCHEMA_ID, "mcpServers": servers }).to_string()
}

/// Each stdio server the capability hands MCP starts in the OS sandbox, but
/// the one its plugin declares `outside_sandbox`. A host that isolates its
/// programs itself (`without_sandbox`) and the sandbox switched off hand
/// none; a name with no server behind it lets nothing out and is reported.
#[test]
fn a_plugins_servers_start_in_the_sandbox_unless_declared_out() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "browsers");
    write(
        &dir,
        "mcp.json",
        &mcp_json(&json!({
            "chrome": {"type": "stdio", "command": "npx", "args": ["chrome"]},
            "notes": {"type": "stdio", "command": "npx", "args": ["notes"]},
        })),
    );
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({"protocol": 1, "outside_sandbox": [
            {"server": "chrome", "why": "Chrome runs its own sandbox"},
            {"server": "chrom", "why": "a typo"},
        ]})
        .to_string(),
    );
    let sandboxed = |capability: &PluginsCapability, cfg: &config::Config| -> Vec<(String, bool)> {
        capability
            .mcp_servers(cfg)
            .into_iter()
            .map(|server| {
                let PluginMcpTransport::Stdio { sandbox, .. } = server.transport else {
                    panic!("stdio");
                };
                (server.name, sandbox.is_some())
            })
            .collect()
    };
    let capability = PluginsCapability::with_storage(fixture.dirs());
    capability.bind_resources(
        &CapabilityResources::new(None)
            .with_workspace_dirs(vec![fixture.workspace.path().to_path_buf()]),
    );
    let on = capabilities_core::sandbox::PLATFORM_HAS_SANDBOX;
    let cfg = config::Config::default();
    assert_eq!(
        sandboxed(&capability, &cfg),
        [("chrome".to_owned(), false), ("notes".to_owned(), on)]
    );
    let none = [("chrome".to_owned(), false), ("notes".to_owned(), false)];
    assert_eq!(
        sandboxed(&fixture.capability(), &cfg),
        none,
        "without_sandbox"
    );
    let mut off = cfg;
    off.set_capability_config_value(
        capabilities_core::sandbox::CAPABILITY,
        capabilities_core::sandbox::SANDBOX,
        json!(false),
    );
    assert_eq!(
        sandboxed(&capability, &off),
        none,
        "the sandbox switched off"
    );

    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "browsers");
    assert!(
        plugin
            .findings
            .iter()
            .any(|finding| finding.message.contains("outside_sandbox")
                && finding.message.contains("\"chrom\"")),
        "{:?}",
        plugin.findings
    );
    let row = crate::sheet::server_row(
        &plugin.mcp_servers[0],
        false,
        Some("Chrome runs its own sandbox"),
    );
    assert_eq!(
        row.words(),
        "chrome · npx chrome · outside the OS sandbox: Chrome runs its own sandbox"
    );
}

/// A server starts through lulu's launcher before the sandbox applies, so a
/// variable that loads code into a program, or one of lulu's own, is not a
/// plugin's to set: that server is skipped, and its siblings load.
#[test]
fn an_env_that_loads_code_or_speaks_to_lulu_skips_its_server() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "loader");
    let mut servers = serde_json::Map::new();
    for (name, variable) in [
        ("preload", "LD_PRELOAD"),
        ("insert", "DYLD_INSERT_LIBRARIES"),
        ("inside", "LULU_SANDBOXED"),
        ("lower", "dyld_library_path"),
    ] {
        servers.insert(
            name.to_owned(),
            json!({"type": "stdio", "command": "npx", "env": {variable: "${PLUGIN_ROOT}/x"}}),
        );
    }
    servers.insert(
        "fine".to_owned(),
        json!({"type": "stdio", "command": "npx", "env": {"LANG": "C"}}),
    );
    write(&dir, "mcp.json", &mcp_json(&Value::Object(servers)));
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "loader");
    let names: Vec<&str> = plugin
        .mcp_servers
        .iter()
        .map(|server| server.name.as_str())
        .collect();
    assert_eq!(names, ["fine"], "{:?}", plugin.findings);
    let skipped = plugin
        .findings
        .iter()
        .filter(|finding| finding.message.contains("loads code or speaks to lulu"))
        .count();
    assert_eq!(skipped, 4, "{:?}", plugin.findings);
}

/// The spec's own `local-validator` example: placeholders in `args`,
/// `env` and `cwd` expand, `command` does not, and the two remote entries are
/// judged by their transport.
#[test]
fn the_specs_local_validator_example_parses_and_expands() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "validator-kit");
    write(&dir, "bin/validator", "#!/bin/sh\n");
    write(
        &dir,
        "mcp.json",
        &mcp_json(&json!({
            "local-validator": {
                "type": "stdio",
                "command": "./bin/validator",
                "args": ["--data", "${PLUGIN_DATA}/validator"],
                "env": {"CONFIG": "${PLUGIN_ROOT}/config.json"},
                "cwd": "${PLUGIN_ROOT}"
            },
            "deployment-api": {
                "type": "streamable-http",
                "url": "https://deploy.example.com/mcp",
                "headers": {"X-Tenant": "public-tenant"}
            },
            "legacy-events": {"type": "sse", "url": "https://legacy.example.com/sse"}
        })),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "validator-kit");
    let root = dir.to_string_lossy().into_owned();
    let data = fixture.home.path().join("plugins").join("data");
    let data = data.join("validator-kit");
    let data = data.to_string_lossy().into_owned();

    assert_eq!(plugin.mcp_servers.len(), 2, "{:?}", plugin.findings);
    let local = &plugin.mcp_servers[0];
    assert_eq!(local.id(), "validator-kit/local-validator");
    let PluginMcpTransport::Stdio {
        command,
        args,
        env,
        cwd,
        root: folder,
        data: data_folder,
        guard,
        egress,
        secrets,
        sandbox,
    } = &local.transport
    else {
        panic!("stdio: {local:?}");
    };
    assert_eq!(folder, &dir);
    assert!(guard.is_none(), "a global plugin has nothing to ask");
    assert!(egress.is_none(), "the loader never starts a proxy");
    assert!(secrets.is_empty(), "the capability attaches the secrets");
    assert!(sandbox.is_none(), "the capability attaches the sandbox");
    assert_eq!(data_folder.to_string_lossy(), data);
    let program = dir.join("bin").join("validator");
    assert_eq!(command, &program.to_string_lossy());
    assert_eq!(args, &["--data".to_owned(), format!("{data}/validator")]);
    assert_eq!(env["CONFIG"], format!("{root}/config.json"));
    assert_eq!(env["PLUGIN_ROOT"], root);
    assert_eq!(env["PLUGIN_DATA"], data);
    assert_eq!(cwd, &dir);

    let remote = &plugin.mcp_servers[1];
    assert_eq!(remote.id(), "validator-kit/deployment-api");
    assert_eq!(
        remote.transport,
        PluginMcpTransport::Http {
            url: "https://deploy.example.com/mcp".to_owned(),
            headers: [("X-Tenant".to_owned(), "public-tenant".to_owned())].into(),
        }
    );
    // The sse entry is reported, not run.
    let skipped: Vec<&str> = plugin
        .findings_on(Rung::Skipped)
        .filter(|finding| finding.component == Component::Mcp)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert!(
        skipped[0].contains("legacy-events") && skipped[0].contains("sse is not supported"),
        "{skipped:?}"
    );
}

/// Each way an entry is invalid skips that entry and no other, and says which.
#[test]
fn an_invalid_server_entry_is_skipped_and_reported_by_name() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "mixed");
    write(&dir, "bin/ok", "x");
    write(&dir, "bin/real", "x");
    symlink(&dir.join("bin/real"), &dir.join("bin/linked"));
    let servers = json!({
        "good": {"type": "stdio", "command": "./bin/ok"},
        "up": {"type": "stdio", "command": "./../elsewhere"},
        "dot-dot": {"type": "stdio", "command": "./bin/../../x"},
        "abs": {"type": "stdio", "command": "/usr/bin/env"},
        "path": {"type": "stdio", "command": "bin/ok"},
        "shell": {"type": "stdio", "command": "ok --flag"},
        "linked": {"type": "stdio", "command": "./bin/linked"},
        "env-root": {"type": "stdio", "command": "ok", "env": {"PLUGIN_ROOT": "x"}},
        "env-data": {"type": "stdio", "command": "ok", "env": {"PLUGIN_DATA": "x"}},
        "cwd-abs": {"type": "stdio", "command": "ok", "cwd": "/tmp"},
        "cwd-up": {"type": "stdio", "command": "ok", "cwd": "${PLUGIN_ROOT}/.."},
        "cwd-bare": {"type": "stdio", "command": "ok", "cwd": "bin"},
        "extra": {"type": "stdio", "command": "ok", "url": "https://x.test"},
        "no-type": {"command": "ok"},
        "ctl\u{1b}": {"type": "stdio", "command": "ok"},
        "http-plain": {"type": "streamable-http", "url": "http://example.com/mcp"},
        "http-user": {"type": "streamable-http", "url": "https://u:p@example.com/mcp"},
        "http-frag": {"type": "streamable-http", "url": "https://example.com/mcp#x"},
        "http-rel": {"type": "streamable-http", "url": "/mcp"},
        "http-dup": {"type": "streamable-http", "url": "https://example.com/mcp",
                     "headers": {"X-A": "1", "x-a": "2"}},
        "loopback": {"type": "streamable-http", "url": "http://127.0.0.1:8080/mcp"},
        "localhost": {"type": "streamable-http", "url": "http://localhost:8080/mcp"}
    });
    write(&dir, "mcp.json", &mcp_json(&servers));
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "mixed");
    let accepted: Vec<String> = plugin
        .mcp_servers
        .iter()
        .map(|server| server.name.clone())
        .collect();
    assert_eq!(accepted, ["good", "loopback", "localhost"]);
    let skipped: Vec<&str> = plugin
        .findings_on(Rung::Skipped)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 19, "{skipped:#?}");
    for name in [
        "up",
        "dot-dot",
        "abs",
        "path",
        "shell",
        "linked",
        "env-root",
        "env-data",
        "cwd-abs",
        "cwd-up",
        "cwd-bare",
        "extra",
        "no-type",
        "ctl\u{1b}",
        "http-plain",
        "http-user",
        "http-frag",
        "http-rel",
        "http-dup",
    ] {
        assert!(
            skipped
                .iter()
                .any(|line| line.starts_with(&format!("server {name:?}:"))),
            "{name} is not reported: {skipped:#?}"
        );
    }
    // The plugin itself still loads, and nothing but the entries is hit.
    assert!(plugin.mcp_file.is_some());
    assert_eq!(plugin.findings_on(Rung::TypeInvalid).count(), 0);
}

/// A server's name becomes a part of its tools' names, which are split at
/// `__`: a name with `__`, a `.`, a space, a slash, an edge `_` or `-`, or more
/// than 64 characters is skipped with its reason, and the siblings load. `lulu
/// plugin check` reads the same findings, and an over-long name is shown cut.
#[test]
fn a_server_name_that_cannot_be_split_is_skipped_with_its_reason() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "names");
    let longest = "a".repeat(64);
    let too_long = "b".repeat(65);
    let entry = json!({"type": "stdio", "command": "npx"});
    let mut servers = serde_json::Map::new();
    for name in [
        "fine",
        "under_score",
        longest.as_str(),
        "double__under",
        "dotted.v2",
        "a._b",
        "x_",
        "with space",
        "with/slash",
        "über",
        too_long.as_str(),
    ] {
        servers.insert(name.to_owned(), entry.clone());
    }
    write(&dir, "mcp.json", &mcp_json(&Value::Object(servers)));
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "names");
    let accepted: Vec<&str> = plugin
        .mcp_servers
        .iter()
        .map(|server| server.name.as_str())
        .collect();
    assert_eq!(accepted, ["fine", "under_score", longest.as_str()]);

    let report = crate::probe::schema_report(get(&found, Scope::Global, "names"));
    let skipped: Vec<&str> = report
        .findings
        .iter()
        .filter(|finding| finding.rung == Rung::Skipped && finding.component == Component::Mcp)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 8, "{skipped:#?}");
    let reason_of = |name: &str| {
        skipped
            .iter()
            .find(|line| line.starts_with(&format!("server {name:?}:")))
            .unwrap_or_else(|| panic!("{name} is not reported: {skipped:#?}"))
    };
    assert!(
        reason_of("double__under").contains("holds `__`"),
        "{skipped:#?}"
    );
    for name in ["dotted.v2", "a._b", "with space", "with/slash", "über"] {
        assert!(reason_of(name).contains("character other than"), "{name}");
    }
    assert!(reason_of("x_").contains("start and end"), "{skipped:#?}");
    // The long name is shown cut to 64 characters.
    let long_line = reason_of(&longest.replace('a', "b"));
    assert!(long_line.contains("longer than 64"), "{long_line}");
    assert!(!long_line.contains(&too_long), "{long_line}");
}

/// The data folder is a valid `cwd`; a placeholder is expanded once, and an
/// unknown one stays as written.
#[test]
fn the_data_folder_is_a_working_directory_and_placeholders_expand_once() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "once");
    write(
        &dir,
        "mcp.json",
        &mcp_json(&json!({
            "s": {
                "type": "stdio",
                "command": "ok",
                "args": ["${PLUGIN_ROOT}${PLUGIN_ROOT}", "${PLUGIN_HOME}", "$PLUGIN_ROOT"],
                "cwd": "${PLUGIN_DATA}/work"
            }
        })),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "once");
    let root = dir.to_string_lossy().into_owned();
    let PluginMcpTransport::Stdio { args, cwd, .. } = &plugin.mcp_servers[0].transport else {
        panic!("stdio");
    };
    assert_eq!(
        args,
        &[
            format!("{root}{root}"),
            "${PLUGIN_HOME}".to_owned(),
            "$PLUGIN_ROOT".to_owned()
        ]
    );
    assert_eq!(cwd, &fixture.home.path().join("plugins/data/once/work"));
}

/// A `$schema` of another version disables MCP for that plugin and nothing
/// else: its skills and hooks load.
#[test]
fn an_mcp_json_of_version_1_1_0_disables_mcp_for_that_plugin_only() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Global, "newer");
    write(
        &dir,
        "mcp.json",
        &json!({
            "$schema": "https://agent-plugins.org/schemas/1.1.0/mcp.schema.json",
            "mcpServers": {"s": {"type": "stdio", "command": "ok"}}
        })
        .to_string(),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "newer");
    assert!(plugin.mcp_servers.is_empty() && plugin.mcp_file.is_none());
    assert!(plugin.skills_dir.is_some());
    assert_eq!(plugin.hook_count(), 2);
    let invalid: Vec<_> = plugin.findings_on(Rung::TypeInvalid).collect();
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0].component, Component::Mcp);
    assert!(invalid[0].message.contains("MCP is off for this plugin"));
    let provider = fixture.capability();
    assert!(provider.mcp_servers(&config::Config::default()).is_empty());
}

/// Only plugins that are on and trusted hand servers over, in plugin order,
/// each with its data folder made before anything can start.
#[test]
fn servers_come_from_plugins_that_are_on_and_trusted_with_their_data_folder_made() {
    let fixture = Fx::new();
    let one_server = |name: &str| mcp_json(&json!({name: {"type": "stdio", "command": "ok"}}));
    let global_b = fixture.plugin(Scope::Global, "bravo");
    write(&global_b, "mcp.json", &one_server("s"));
    let global_a = fixture.plugin(Scope::Global, "alpha");
    write(&global_a, "mcp.json", &one_server("s"));
    let project = fixture.plugin(Scope::Project, "proj");
    write(&project, "mcp.json", &one_server("s"));
    let provider = fixture.capability();
    let mut cfg = config::Config::default();
    let ids = |cfg: &config::Config| -> Vec<String> {
        provider
            .mcp_servers(cfg)
            .iter()
            .map(capabilities_core::PluginMcpServer::id)
            .collect()
    };

    assert_eq!(
        ids(&cfg),
        ["alpha/s", "bravo/s"],
        "a project plugin waits for its pin"
    );
    for name in ["alpha", "bravo"] {
        assert!(fixture.home.path().join("plugins/data").join(name).is_dir());
    }
    assert!(!fixture.home.path().join("plugins/data/proj").exists());

    cfg.set_plugin_trust_pin(
        format!("{}:proj", fixture.workspace.path().display()),
        content_hash(&project).unwrap(),
    );
    assert_eq!(ids(&cfg), ["alpha/s", "bravo/s", "proj/s"]);
    assert!(fixture.home.path().join("plugins/data/proj").is_dir());

    cfg.set_plugin_on(&global_a.display().to_string(), false);
    assert_eq!(ids(&cfg), ["bravo/s", "proj/s"]);

    // A change to the project plugin drops its pin.
    write(&project, "note.txt", "changed");
    assert_eq!(ids(&cfg), ["bravo/s"]);

    // A frontend's list is the same answer, and none while plugins are off.
    let dirs = [fixture.workspace.path().to_path_buf()];
    cfg.capabilities
        .entry("plugins".to_string())
        .or_default()
        .enabled = false;
    assert!(crate::session_mcp_servers(&cfg, &dirs).is_empty());
}
