//! Configure and the turn: profiles, a steady index, the size cut, switches and folders.

use super::*;

/// A context for a session that chose `profile`.
fn session_with_profile(profile: config::Profile) -> CapabilityContext {
    let ctx = CapabilityContext::detached();
    capabilities_core::profile_setting(config::DEFAULT_PROFILE)
        .set(&ctx.session.state, profile.as_str())
        .expect("every profile is a value of the setting");
    ctx
}

/// Two sessions with different profiles each get their own profile's skills:
/// the index, the chat commands, the listing and `use_skill` all follow the
/// session, and a session that chose none reads the configured default.
#[tokio::test]
async fn each_session_reads_its_own_profiles_skills() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    let global = |name: &str| skill(SkillRoot::Global, workspace.path(), name, name, name);
    capability.set_test_skills_for(config::Profile::Agents, vec![global("agents-only")]);
    capability.set_test_skills_for(config::Profile::Claude, vec![global("claude-only")]);
    let agents = session_with_profile(config::Profile::Agents);
    let claude = session_with_profile(config::Profile::Claude);

    for (ctx, own, other) in [
        (&agents, "agents-only", "claude-only"),
        (&claude, "claude-only", "agents-only"),
    ] {
        let index = crate::presentation::index(&capability, ctx).expect("a visible skill");
        assert!(index.contains(&format!("- {own}:")), "{index}");
        assert!(!index.contains(other), "{index}");
        let commands: Vec<String> = capability
            .dynamic_slash_commands(ctx)
            .into_iter()
            .map(|command| command.name)
            .collect();
        assert_eq!(commands, [own]);
        assert!(capability.list_message(ctx).contains(own));
        let args = |name: &str| UseSkillArgs {
            name: name.to_string(),
            file: None,
        };
        assert!(capability.use_skill(ctx.clone(), args(own)).await.is_ok());
        let error = capability
            .use_skill(ctx.clone(), args(other))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("The skills are: {own}.")),
            "{error}"
        );
        assert!(matches!(
            capability.run_slash(other, "", ctx).await,
            SlashOutcome::Unhandled
        ));
    }
    assert_eq!(
        index(&capability),
        crate::presentation::index(&capability, &agents)
    );

    // The index reaches each session's own requests, at the end of the
    // system prompt.
    let mut messages = Vec::new();
    let mut tool_defs = Vec::new();
    let mut suffix = "earlier".to_string();
    let mut edit = capabilities_core::RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tool_defs,
    };
    capability.before_request(&claude, &mut edit).await;
    assert!(suffix.starts_with("earlier\n\n## Skills\n"), "{suffix}");
    assert!(suffix.contains("- claude-only:") && !suffix.contains("agents-only"));
}

/// Configuring discovers every profile's folders, and the configured profile
/// is the default a session that chose none reads.
#[test]
fn configure_discovers_every_profile_and_keeps_the_configured_default() {
    scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    for (folder, name) in [
        (".agents/skills", "from-agents"),
        (".claude/skills", "from-claude"),
    ] {
        let dir = workspace.path().join(folder).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {name}\n---\nBody"),
        )
        .unwrap();
    }
    let capability = SkillsCapability::default();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![workspace.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Claude);
    capability.configure(&cfg);

    let names = |ctx: &CapabilityContext| capability.skill_names(ctx);
    let default = names(&CapabilityContext::detached());
    assert!(default.contains(&"from-claude".to_string()), "{default:?}");
    assert!(!default.contains(&"from-agents".to_string()), "{default:?}");
    let agents = names(&session_with_profile(config::Profile::Agents));
    assert!(agents.contains(&"from-agents".to_string()), "{agents:?}");
    assert!(!agents.contains(&"from-claude".to_string()), "{agents:?}");
}

/// The system text a request would carry from this capability, in a session.
async fn index_in_request(capability: &SkillsCapability, ctx: &CapabilityContext) -> String {
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut tools = Vec::new();
    let mut edit = capabilities_core::RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tools,
    };
    capability.before_request(ctx, &mut edit).await;
    suffix
}

/// A skill found while a turn runs (discovery finishing, a reload) must not
/// change the system text mid-turn: an engine caches its start. The turn's
/// requests carry the index the turn began with, and the next turn the new one.
#[tokio::test]
async fn the_index_does_not_change_inside_a_turn() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    let ctx = CapabilityContext::detached();
    capability.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "one",
        "First",
        "1",
    )]);

    let first = index_in_request(&capability, &ctx).await;
    assert!(first.contains("- one: First"), "{first}");

    capability.set_test_skills(vec![
        skill(SkillRoot::Global, workspace.path(), "one", "First", "1"),
        skill(SkillRoot::Global, workspace.path(), "two", "Second", "2"),
    ]);
    assert_eq!(
        index_in_request(&capability, &ctx).await,
        first,
        "same turn"
    );

    capability.after_turn(&ctx).await;
    let next = index_in_request(&capability, &ctx).await;
    assert!(next.contains("- two: Second"), "next turn: {next}");
}

/// A turn that starts with no skills keeps its system text empty of them even
/// when one turns up, and a preview between turns shows the live index.
#[tokio::test]
async fn a_turn_without_skills_stays_without_them_and_a_preview_is_live() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    let ctx = CapabilityContext::detached();
    assert_eq!(index_in_request(&capability, &ctx).await, "");
    capability.set_test_skills(vec![skill(
        SkillRoot::Global,
        workspace.path(),
        "new",
        "New",
        "n",
    )]);
    assert_eq!(index_in_request(&capability, &ctx).await, "", "same turn");

    capability.after_turn(&ctx).await;
    let mut preview = ctx.clone();
    preview.run.dry_run = true;
    assert!(index_in_request(&capability, &preview)
        .await
        .contains("- new: New"));
    assert!(index_in_request(&capability, &ctx)
        .await
        .contains("- new: New"));
}

#[tokio::test]
async fn a_skill_body_cut_at_the_size_limit_is_truncated() {
    // The body is capped when the skill loads; the load says so in its code,
    // like every other capped payload.
    let workspace = tempfile::tempdir().unwrap();
    let skill_dir = workspace.path().join("global");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![Skill {
        name: "global".to_string(),
        description: "Global desc".to_string(),
        body: "Body".to_string(),
        body_truncated: true,
        dir: skill_dir,
        root: SkillRoot::Global,
        folder: crate::skill::Folder::Convention,
        workspace: None,
        content_hash: "g".to_string(),
    }]);

    let response = capability
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "global".to_string(),
                file: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(response.code, capabilities_core::ToolCode::Truncated);
    // The rest is on disk, and the remedy names the file to `read`.
    let next = response
        .next
        .clone()
        .expect("a cut skill says what to do next");
    assert!(
        next.contains("`read`") && next.contains("SKILL.md"),
        "{next}"
    );
    assert!(response.data.unwrap().content.ends_with("Body"));
}

/// An off skill is listed in the sheet and nowhere else: not in the index, no
/// `/name` command, and `use_skill` and `/name` both say it is off; a global
/// skill switches the same way.
#[tokio::test]
async fn an_off_skill_is_in_no_index_command_or_tool() {
    let workspace = tempfile::tempdir().unwrap();
    let capability = SkillsCapability::default();
    capability.set_test_skills(vec![
        skill(
            SkillRoot::Global,
            workspace.path(),
            "kept",
            "Kept desc",
            "k",
        ),
        skill(
            SkillRoot::Global,
            workspace.path(),
            "quiet",
            "Quiet desc",
            "q",
        ),
    ]);
    let mut cfg = config::Config::default();
    cfg.set_skill_on(
        &crate::switch_key(&capability.state.skills_of(config::DEFAULT_PROFILE)[1]),
        false,
    );
    *capability.state.off.write().recover_poisoned() = cfg.skills_off();

    let instructions = index(&capability).unwrap();
    assert!(instructions.contains("- kept: Kept desc"));
    assert!(!instructions.contains("quiet"), "{instructions}");
    let commands: Vec<String> = capability
        .dynamic_slash_commands(&CapabilityContext::detached())
        .into_iter()
        .map(|command| command.name)
        .collect();
    assert_eq!(commands, ["kept"]);
    let SlashOutcome::SysMsg(said) = capability
        .run_slash("quiet", "", &CapabilityContext::detached())
        .await
    else {
        panic!("an off skill's command is answered, not run");
    };
    assert_eq!(said, crate::off_words("quiet"));
    let refused = capability
        .use_skill(
            CapabilityContext::detached(),
            UseSkillArgs {
                name: "quiet".to_string(),
                file: None,
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        "The `quiet` skill is switched off, so it did not load. Do the task without it, and say in your answer that the skill is off."
    );
}

/// A switch a client writes reaches the agent: `/skills off` saved to the
/// config and the capability configured from it (as a reload does) takes the
/// skill out of the index and the commands; `on` brings it back.
#[tokio::test]
async fn a_switch_written_to_the_config_reaches_the_agent() {
    use crate::ops::{run, Command, Place, SkillFormNext};

    scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    let dirs = vec![workspace.path().to_path_buf()];
    let capability = SkillsCapability::default();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None).with_workspace_dirs(dirs.clone()),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Off);
    let apply = |command: Command, cfg: &mut config::Config| {
        let place = Place {
            config: &cfg.clone(),
            homes: crate::SkillHomes::machine(),
            profile: config::Profile::Off,
            workspace_dirs: &dirs,
            plugin_roots: &[],
        };
        let SkillFormNext::Save(saved) = run(command, &place) else {
            panic!("the form saves");
        };
        for change in &saved.changes {
            change.apply(cfg);
        }
        capability.configure(cfg);
    };
    for name in ["kept", "quiet"] {
        apply(
            Command::New {
                name: name.to_string(),
                project: true,
            },
            &mut cfg,
        );
    }
    let commands = |capability: &SkillsCapability| -> Vec<String> {
        capability
            .dynamic_slash_commands(&CapabilityContext::detached())
            .into_iter()
            .map(|command| command.name)
            .collect()
    };
    assert_eq!(commands(&capability), ["kept", "quiet"]);

    let switch = |on| Command::Switch {
        name: "quiet".to_string(),
        on,
    };
    apply(switch(false), &mut cfg);
    assert_eq!(commands(&capability), ["kept"]);
    let instructions = index(&capability).unwrap();
    assert!(instructions.contains("- kept:"), "{instructions}");
    assert!(!instructions.contains("quiet"), "{instructions}");

    apply(switch(true), &mut cfg);
    assert_eq!(commands(&capability), ["kept", "quiet"]);
}

/// The `folders` list: entries are set in place, appended when new, read back
/// in order with the unreadable ones skipped, matched by the folder they
/// spell, and an emptied list takes the key away.
#[test]
fn the_folders_setting_round_trips_in_the_config() {
    use crate::config_access::FolderSetting;
    let setting = |path: &str, on| FolderSetting {
        path: path.to_string(),
        on,
    };
    let mut cfg = config::Config::default();
    assert!(cfg.skills_folders().is_empty());
    cfg.remove_skill_folder("~/x");
    assert!(cfg.skills_folders().is_empty(), "nothing to remove");

    cfg.set_skill_folder("~/.claude/skills", true);
    cfg.set_skill_folder("tools/skills", true);
    cfg.set_skill_folder("~/.claude/skills", false);
    assert_eq!(
        cfg.skills_folders(),
        [
            setting("~/.claude/skills", false),
            setting("tools/skills", true)
        ],
        "the entry of a path changes in place"
    );
    cfg.set_skill_folder("~/.claude/skills/", true);
    assert_eq!(
        cfg.skills_folders(),
        [
            setting("~/.claude/skills/", true),
            setting("tools/skills", true)
        ],
        "a spelling of the same folder is the same entry"
    );

    let yaml = serde_yaml::to_string(&cfg).unwrap();
    let reparsed: config::Config = serde_yaml::from_str(&yaml).unwrap();
    assert_eq!(reparsed.skills_folders(), cfg.skills_folders());

    cfg.set_capability_config_value(
        "skills",
        "folders",
        serde_json::json!([{"path": "a", "on": true}, "text", {"path": "b"}, {"on": true}]),
    );
    assert_eq!(cfg.skills_folders(), [setting("a", true)]);

    cfg.remove_skill_folder("./a/");
    assert!(
        cfg.skills_folders().is_empty(),
        "an entry is matched by the folder it spells"
    );
    let mut cfg = config::Config::default();
    cfg.set_skill_folder("a", true);
    cfg.set_skill_folder("b", false);
    cfg.remove_skill_folder("a");
    assert_eq!(cfg.skills_folders(), [setting("b", false)]);
    cfg.remove_skill_folder("b");
    assert_eq!(cfg.capability_config_value("skills", "folders"), None);
}

/// Folder forms written to the config reach the agent: switching a
/// convention's folder on finds its skills, adding a folder reads it (a
/// reload too, from the config the agent last applied), switching off and
/// removing take them out again.
#[tokio::test]
async fn a_folder_form_written_to_the_config_reaches_the_agent() {
    use crate::ops::{run, Command, Place, SkillFormNext};

    scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    let dirs = vec![workspace.path().to_path_buf()];
    for (folder, name) in [
        (".claude/skills", "from-claude"),
        ("tools/skills", "from-tools"),
    ] {
        let dir = workspace.path().join(folder).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {name}\n---\nBody"),
        )
        .unwrap();
    }
    let capability = SkillsCapability::default();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None).with_workspace_dirs(dirs.clone()),
    );
    let mut cfg = config::Config::default();
    capability.configure(&cfg);
    let ctx = CapabilityContext::detached();
    let has = |name: &str| capability.skill_names(&ctx).contains(&name.to_string());
    assert!(!has("from-claude") && !has("from-tools"));

    let apply = |command: Command, cfg: &mut config::Config| {
        let place = Place {
            config: &cfg.clone(),
            homes: crate::SkillHomes::machine(),
            profile: config::DEFAULT_PROFILE,
            workspace_dirs: &dirs,
            plugin_roots: &[],
        };
        let SkillFormNext::Save(saved) = run(command, &place) else {
            panic!("the form saves");
        };
        for change in &saved.changes {
            change.apply(cfg);
        }
        capability.configure(cfg);
    };
    let switch = |path: &str, on| Command::FolderSwitch {
        path: path.to_string(),
        on,
    };
    apply(switch(".claude/skills/", true), &mut cfg);
    assert!(has("from-claude") && !has("from-tools"));
    apply(Command::FolderAdd("./tools/skills".to_string()), &mut cfg);
    assert!(has("from-claude") && has("from-tools"));

    let dir = workspace.path().join("tools/skills/later");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: later\ndescription: later\n---\nBody",
    )
    .unwrap();
    assert!(!has("later"));
    assert!(
        capability.reload_message(&ctx).contains("1 added"),
        "a reload reads the folders of the config last applied"
    );
    assert!(has("later"));

    apply(switch(".claude/skills", false), &mut cfg);
    assert!(!has("from-claude") && has("from-tools"));
    apply(Command::FolderRemove("tools/skills".to_string()), &mut cfg);
    assert!(!has("from-tools") && !has("later"));
    assert_eq!(cfg.skills_folders().len(), 1, "only the switch is left");
}
