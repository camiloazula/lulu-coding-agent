//! A switch, trust or removal reaches the hooks, the skills and the servers at once.

use super::*;

/// A trusted project plugin whose hook file changed is untrusted after the
/// next scan, and a reload says so.
#[test]
fn a_changed_hook_file_flips_a_trusted_project_plugin_to_untrusted_on_reload() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(true, "proj");
    let mut cfg = config();
    saved(fixture.run(trust("proj", true), &cfg), &mut cfg);
    fixture.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(fixture.dirs.clone()),
    );
    fixture.plugins.configure(&cfg);
    let found = fixture.plugins.found();
    assert_eq!(fixture.plugins.state_of(&found[0]), PluginState::On);

    // The hook file is edited (a longer timeout).
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "hooks": {
                "before_tool": {
                    "command": ["./dev.lulu/hook", "deny_tool", "bash"],
                    "timeout_ms": 9000
                }
            }
        }),
    );

    // The reload form says which plugin changed...
    let PluginFormNext::Save(reloaded) = fixture.run(Command::Reload, &cfg) else {
        panic!("a reload saves");
    };
    assert!(
        reloaded.words.contains("proj changed since you trusted it"),
        "{}",
        reloaded.words
    );
    // ...and the scan it triggers leaves it untrusted, on the rows too.
    fixture.plugins.configure(&cfg);
    let found = fixture.plugins.found();
    assert_eq!(fixture.plugins.state_of(&found[0]), PluginState::Untrusted);
    assert_eq!(fixture.state(&cfg, "proj"), PluginState::Untrusted);
    let rows = fixture.plugins.status_rows(&CapabilityContext::detached());
    assert!(
        rows.iter()
            .any(|row| row.field == "plugin proj (project)" && row.value.starts_with("untrusted")),
        "{rows:?}"
    );

    // Trusting it again pins the new content.
    saved(fixture.run(trust("proj", true), &cfg), &mut cfg);
    assert_eq!(fixture.state(&cfg, "proj"), PluginState::On);
}

/// `/plugins off <name>` is one step for all three parts: in the very rebuild
/// that carries the switch, the hooks are gone, the skills are gone, and the
/// server is closed; `on` brings them back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_stops_the_hooks_the_skills_and_the_servers_in_one_step() {
    let fixture = Fx::new();
    fixture.full_plugin(false, "bundle");
    let mut cfg = config();

    let bundle = fixture.build(&cfg);
    fixture.settled();
    assert!(
        matches!(fixture.bash_gate(&bundle).await, ToolGate::Deny { .. }),
        "the plugin's hook refuses bash"
    );
    assert_eq!(fixture.skill_names(&bundle), ["bundle-skill"]);
    assert_eq!(
        fixture.server_tools(),
        [
            "mcp__bundle__local__getenv",
            "mcp__bundle__local__lookup",
            "mcp__bundle__local__search_fixture",
            "mcp__bundle__local__where"
        ]
    );

    let off = saved(fixture.run(switch("bundle", false), &cfg), &mut cfg);
    assert!(
        off.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        off.words
    );
    let bundle = fixture.build(&cfg);
    assert!(
        matches!(fixture.bash_gate(&bundle).await, ToolGate::Proceed),
        "no hook runs"
    );
    assert!(
        fixture.skill_names(&bundle).is_empty(),
        "no skill is offered"
    );
    assert!(
        fixture.server_tools().is_empty(),
        "no server tool is offered"
    );
    fixture.settled();
    assert!(fixture.mcp.server_statuses().is_empty(), "no server runs");

    let on = saved(fixture.run(switch("bundle", true), &cfg), &mut cfg);
    assert!(
        on.words.contains("Reloaded skills: 1 added, 0 removed."),
        "{}",
        on.words
    );
    let bundle = fixture.build(&cfg);
    fixture.settled();
    assert!(matches!(
        fixture.bash_gate(&bundle).await,
        ToolGate::Deny { .. }
    ));
    assert_eq!(fixture.skill_names(&bundle), ["bundle-skill"]);
    assert_eq!(fixture.server_tools().len(), 4);
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Trust and untrust reach all three parts of a project plugin the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trust_and_untrust_reach_the_hooks_the_skills_and_the_servers_in_one_step() {
    let fixture = Fx::new();
    fixture.full_plugin(true, "proj");
    let mut cfg = config();

    let bundle = fixture.build(&cfg);
    fixture.settled();
    assert!(matches!(
        fixture.bash_gate(&bundle).await,
        ToolGate::Proceed
    ));
    assert!(fixture.skill_names(&bundle).is_empty());
    assert!(fixture.server_tools().is_empty());

    saved(fixture.run(trust("proj", true), &cfg), &mut cfg);
    let bundle = fixture.build(&cfg);
    fixture.settled();
    assert!(matches!(
        fixture.bash_gate(&bundle).await,
        ToolGate::Deny { .. }
    ));
    assert_eq!(fixture.skill_names(&bundle), ["proj-skill"]);
    assert_eq!(fixture.server_tools().len(), 4);

    saved(fixture.run(trust("proj", false), &cfg), &mut cfg);
    let bundle = fixture.build(&cfg);
    assert!(matches!(
        fixture.bash_gate(&bundle).await,
        ToolGate::Proceed
    ));
    assert!(fixture.skill_names(&bundle).is_empty());
    assert!(fixture.server_tools().is_empty());
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Removing a plugin through the form and rebuilding leaves none of its
/// three parts, and the skills words say what went.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remove_takes_the_three_parts_with_the_folder() {
    let fixture = Fx::new();
    fixture.full_plugin(false, "bundle");
    let mut cfg = config();
    let _bundle = fixture.build(&cfg);
    fixture.settled();
    assert_eq!(fixture.server_tools().len(), 4);

    let PluginFormNext::Ask(removal) = fixture.run(remove("bundle"), &cfg) else {
        panic!("a removal asks first");
    };
    let gone = saved(removal.confirm(&fixture.place(&cfg)), &mut cfg);
    assert!(
        gone.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        gone.words
    );
    let bundle = fixture.build(&cfg);
    assert!(matches!(
        fixture.bash_gate(&bundle).await,
        ToolGate::Proceed
    ));
    assert!(fixture.skill_names(&bundle).is_empty());
    assert!(fixture.server_tools().is_empty());
    assert!(
        fixture.data("bundle").is_dir(),
        "the plugin's data folder stays after its removal"
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// What a removal does on Windows before it deletes a folder, asked here on
/// every platform: the servers that run from the folder are closed, and no
/// other plugin's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_folders_programs_closes_that_plugins_server_alone() {
    let fixture = Fx::new();
    let folder = fixture.full_plugin(false, "bundle");
    fixture.full_plugin(false, "other");
    let _bundle = fixture.build(&config());
    fixture.settled();
    let connected = || -> Vec<(String, bool)> {
        fixture
            .mcp
            .server_statuses()
            .into_iter()
            .map(|server| (server.id, server.connected))
            .collect()
    };
    let server = |plugin: &str, up: bool| (format!("{plugin}/local"), up);
    assert_eq!(connected(), [server("bundle", true), server("other", true)]);

    capabilities_core::stop_programs_in(&folder);
    assert_eq!(
        connected(),
        [server("bundle", false), server("other", true)]
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The capability's own `/plugins` (a run with no client of its own) lists
/// the plugins and reloads; the forms that change one are the clients'.
#[tokio::test]
async fn the_capabilitys_slash_command_lists_reloads_and_leaves_the_forms_to_clients() {
    use capabilities_core::SlashOutcome;
    let fixture = Fx::new();
    fixture.skill_plugin(false, "notes");
    fixture.skill_plugin(true, "proj");
    let cfg = config();
    let bundle = fixture.build(&cfg);
    let ctx = bundle.session_context("s");
    let say = |outcome: SlashOutcome| match outcome {
        SlashOutcome::SysMsg(text) => text,
        other => panic!("a message, got {other:?}"),
    };

    assert_eq!(fixture.plugins.slash_commands()[0].name, "plugins");
    let list = say(fixture.plugins.run_slash("plugins", "", &ctx).await);
    assert!(
        list.contains("| notes |") && list.contains("| on |"),
        "{list}"
    );
    assert!(
        list.contains("| proj |") && list.contains("| untrusted |"),
        "{list}"
    );
    assert!(list.contains(".lulu/plugins"), "{list}");
    let filtered = say(fixture.plugins.run_slash("plugins", "pro", &ctx).await);
    assert!(
        filtered.contains("| proj |") && !filtered.contains("| notes |"),
        "{filtered}"
    );
    let none = say(fixture.plugins.run_slash("plugins", "zzz", &ctx).await);
    assert!(none.contains("No plugin has"), "{none}");

    fixture.skill_plugin(false, "late");
    let reloaded = say(fixture.plugins.run_slash("plugins", "reload", &ctx).await);
    assert_eq!(reloaded, "Reloaded plugins: 3 found, 2 on.");

    let elsewhere = say(fixture
        .plugins
        .run_slash("plugins", "off notes", &ctx)
        .await);
    assert!(elsewhere.starts_with("Usage: /plugins"), "{elsewhere}");
    assert!(matches!(
        fixture.plugins.run_slash("other", "", &ctx).await,
        SlashOutcome::Unhandled
    ));
}
