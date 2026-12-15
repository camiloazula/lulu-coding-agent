//! A switch, trust or removal reaches the hooks, the skills and the servers at once.

use super::*;

/// A trusted project plugin whose hook file changed is untrusted after the
/// next scan, and a reload says so.
#[test]
fn a_changed_hook_file_flips_a_trusted_project_plugin_to_untrusted_on_reload() {
    let fx = Fx::new();
    let dir = fx.full_plugin(true, "proj");
    let mut cfg = config();
    saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    fx.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None).with_workspace_dirs(fx.dirs.clone()),
    );
    fx.plugins.configure(&cfg);
    let found = fx.plugins.found();
    assert_eq!(fx.plugins.state_of(&found[0]), PluginState::On);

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
    let PluginFormNext::Save(reloaded) = fx.run(Command::Reload, &cfg) else {
        panic!("a reload saves");
    };
    assert!(
        reloaded.words.contains("proj changed since you trusted it"),
        "{}",
        reloaded.words
    );
    // ...and the scan it triggers leaves it untrusted, on the rows too.
    fx.plugins.configure(&cfg);
    let found = fx.plugins.found();
    assert_eq!(fx.plugins.state_of(&found[0]), PluginState::Untrusted);
    assert_eq!(fx.state(&cfg, "proj"), PluginState::Untrusted);
    let rows = fx.plugins.status_rows(&CapabilityContext::detached());
    assert!(
        rows.iter()
            .any(|row| row.field == "plugin proj (project)" && row.value.starts_with("untrusted")),
        "{rows:?}"
    );

    // Trusting it again pins the new content.
    saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    assert_eq!(fx.state(&cfg, "proj"), PluginState::On);
}

/// `/plugins off <name>` is one step for all three parts: in the very rebuild
/// that carries the switch, the hooks are gone, the skills are gone, and the
/// server is closed; `on` brings them back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_stops_the_hooks_the_skills_and_the_servers_in_one_step() {
    let fx = Fx::new();
    fx.full_plugin(false, "bundle");
    let mut cfg = config();

    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(
        matches!(fx.bash_gate(&bundle).await, ToolGate::Deny { .. }),
        "the plugin's hook refuses bash"
    );
    assert_eq!(fx.skill_names(&bundle), ["bundle-skill"]);
    assert_eq!(
        fx.server_tools(),
        [
            "mcp__bundle__local__getenv",
            "mcp__bundle__local__lookup",
            "mcp__bundle__local__search_fixture",
            "mcp__bundle__local__where"
        ]
    );

    let off = saved(fx.run(switch("bundle", false), &cfg), &mut cfg);
    assert!(
        off.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        off.words
    );
    let bundle = fx.build(&cfg);
    assert!(
        matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed),
        "no hook runs"
    );
    assert!(fx.skill_names(&bundle).is_empty(), "no skill is offered");
    assert!(fx.server_tools().is_empty(), "no server tool is offered");
    fx.settled();
    assert!(fx.mcp.server_statuses().is_empty(), "no server runs");

    let on = saved(fx.run(switch("bundle", true), &cfg), &mut cfg);
    assert!(
        on.words.contains("Reloaded skills: 1 added, 0 removed."),
        "{}",
        on.words
    );
    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Deny { .. }));
    assert_eq!(fx.skill_names(&bundle), ["bundle-skill"]);
    assert_eq!(fx.server_tools().len(), 4);
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Trust and untrust reach all three parts of a project plugin the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trust_and_untrust_reach_the_hooks_the_skills_and_the_servers_in_one_step() {
    let fx = Fx::new();
    fx.full_plugin(true, "proj");
    let mut cfg = config();

    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed));
    assert!(fx.skill_names(&bundle).is_empty());
    assert!(fx.server_tools().is_empty());

    saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Deny { .. }));
    assert_eq!(fx.skill_names(&bundle), ["proj-skill"]);
    assert_eq!(fx.server_tools().len(), 4);

    saved(fx.run(trust("proj", false), &cfg), &mut cfg);
    let bundle = fx.build(&cfg);
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed));
    assert!(fx.skill_names(&bundle).is_empty());
    assert!(fx.server_tools().is_empty());
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Removing a plugin through the form and rebuilding leaves none of its
/// three parts, and the skills words say what went.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remove_takes_the_three_parts_with_the_folder() {
    let fx = Fx::new();
    fx.full_plugin(false, "bundle");
    let mut cfg = config();
    let _bundle = fx.build(&cfg);
    fx.settled();
    assert_eq!(fx.server_tools().len(), 4);

    let PluginFormNext::Ask(removal) = fx.run(remove("bundle"), &cfg) else {
        panic!("a removal asks first");
    };
    let gone = saved(removal.confirm(&fx.place(&cfg)), &mut cfg);
    assert!(
        gone.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        gone.words
    );
    let bundle = fx.build(&cfg);
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed));
    assert!(fx.skill_names(&bundle).is_empty());
    assert!(fx.server_tools().is_empty());
    assert!(
        fx.data("bundle").is_dir(),
        "the plugin's data folder stays after its removal"
    );
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The capability's own `/plugins` (a run with no client of its own) lists
/// the plugins and reloads; the forms that change one are the clients'.
#[tokio::test]
async fn the_capabilitys_slash_command_lists_reloads_and_leaves_the_forms_to_clients() {
    use capabilities_core::SlashOutcome;
    let fx = Fx::new();
    fx.skill_plugin(false, "notes");
    fx.skill_plugin(true, "proj");
    let cfg = config();
    let bundle = fx.build(&cfg);
    let ctx = bundle.session_context("s");
    let say = |outcome: SlashOutcome| match outcome {
        SlashOutcome::SysMsg(text) => text,
        other => panic!("a message, got {other:?}"),
    };

    assert_eq!(fx.plugins.slash_commands()[0].name, "plugins");
    let list = say(fx.plugins.run_slash("plugins", "", &ctx).await);
    assert!(
        list.contains("| notes |") && list.contains("| on |"),
        "{list}"
    );
    assert!(
        list.contains("| proj |") && list.contains("| untrusted |"),
        "{list}"
    );
    assert!(list.contains(".lulu/plugins"), "{list}");
    let filtered = say(fx.plugins.run_slash("plugins", "pro", &ctx).await);
    assert!(
        filtered.contains("| proj |") && !filtered.contains("| notes |"),
        "{filtered}"
    );
    let none = say(fx.plugins.run_slash("plugins", "zzz", &ctx).await);
    assert!(none.contains("No plugin has"), "{none}");

    fx.skill_plugin(false, "late");
    let reloaded = say(fx.plugins.run_slash("plugins", "reload", &ctx).await);
    assert_eq!(reloaded, "Reloaded plugins: 3 found, 2 on.");

    let elsewhere = say(fx.plugins.run_slash("plugins", "off notes", &ctx).await);
    assert!(elsewhere.starts_with("Usage: /plugins"), "{elsewhere}");
    assert!(matches!(
        fx.plugins.run_slash("other", "", &ctx).await,
        SlashOutcome::Unhandled
    ));
}
