//! The Plugins page's boards, its keys, and the Add menu's plugins reaching the page.

use super::plugins::{press_on, type_into_add, waits_for};
use super::*;

/// The Plugins board: three project plugins in three states and a global
/// one, `redact-paths` opened (its hooks with the matcher, the timeout or the
/// `async` mark and the result of its last check, its server and what can be
/// done with it), and under them the registry's plugins to install.
#[expect(
    clippy::panic,
    reason = "a board's setup step that fails should fail loudly"
)]
pub(crate) fn plugins_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    use lulu_sdk::capabilities::plugins::ops::{self, Command, Place, PluginFormNext};

    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = named_rig(&mut cx);
    let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
    three_plugins(&folder);
    global_plugin(
        "session-notes",
        "Keeps a running summary of the session in a file",
    );
    // redact-paths trusted and on, shell-guard asking, turn-log trusted and off.
    for command in [
        Command::Trust {
            name: "redact-paths".into(),
            trust: true,
        },
        Command::Trust {
            name: "turn-log".into(),
            trust: true,
        },
        Command::Switch {
            name: "turn-log".into(),
            on: false,
        },
    ] {
        let config = rig.saver.config();
        let place = Place {
            config: &config,
            home: agent::StorageDirs::lulu_home(),
            profile: config.profile(),
            workspace_dirs: std::slice::from_ref(&folder),
            skill_names: None,
        };
        let step = match ops::run(command, &place) {
            PluginFormNext::AskTrust(ask) => ask.confirm(&place),
            step => step,
        };
        let PluginFormNext::Save(saved) = step else {
            panic!("the board's change is saved");
        };
        rig.saver.with_docs(|cfg, global, writer| {
            agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
                for change in &saved.changes {
                    change.apply(doc);
                }
            });
        });
    }
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    // redact-paths is the second row (global plugins come first).
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("plugin", 1_u32), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    crate::golden::record(&image, out, &crate::golden::named("app-plugins", dark));
    // Take the plugins out of the Lulu home again: the boards after this one
    // read it too.
    plugins_home();
}

/// The Plugins board with no plugin: the empty line, the registry's plugins
/// to install, and the Add plugin menu open under its chevron.
pub(crate) fn plugins_empty_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = named_rig(&mut cx);
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click("plugins-add-menu", cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    crate::golden::record(
        &image,
        out,
        &crate::golden::named("app-plugins-empty", dark),
    );
}

/// The plan board: the Add panel showing what installing a folder would do,
/// before anything of it runs. The plugin has a hook, a key it asks for and a
/// server that runs outside the OS sandbox on a folder outside the plugin's,
/// which is its warning. Its folder is in the boards' scratch, so its path is
/// the same on every run.
pub(crate) fn plugins_plan_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    plugins_home();
    registry_says(
        &mut cx,
        Ok(lulu_sdk::capabilities::plugins::registry::Index::default()),
    );
    let dir = plan_source(&crate::golden::emptied(
        &crate::golden::scratch().join("plugin-plan"),
    ));
    let rig = named_rig(&mut cx);
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    press_on(&mut cx, &rig, "plugins-add".into());
    type_into_add(&mut cx, &rig, &dir.display().to_string());
    press_on(&mut cx, &rig, "plugins-install".into());
    assert!(
        waits_for(&mut cx, &rig, "plugin-plan".into()),
        "the plan is shown"
    );
    rig.frame(&mut cx);
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    crate::golden::record(&image, out, &crate::golden::named("app-plugins-plan", dark));
    // Let the plan go, and what it fetched, before the boards after this one.
    press_on(&mut cx, &rig, "plugin-plan-cancel".into());
    plugins_home();
}

/// The plugin of the plan board, in `folder`.
fn plan_source(folder: &Path) -> std::path::PathBuf {
    let dir = folder.join("session-notes");
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    let schema = "https://agent-plugins.org/schemas/1.0.0";
    std::fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{"$schema":"{schema}/plugin.schema.json","name":"session-notes","version":"0.2.0","description":"Keeps a running summary of the session in a file"}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("mcp.json"),
        format!(
            r#"{{"$schema":"{schema}/mcp.schema.json","mcpServers":{{
                "notes":{{"type":"stdio","command":"npx","args":["-y","notes-mcp@1.2.0","../notes"],"env":{{"NOTES_DIR":"notes"}}}}}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        r#"{"protocol":1,
            "hooks":{"after_turn":{"command":["./dev.lulu/log"],"async":true}},
            "outside_sandbox":[{"server":"notes","why":"It writes beside the project"}],
            "secrets":[{"server":"notes","env":"NOTES_API_KEY","label":"Notes key"}]}"#,
    )
    .unwrap();
    dir
}

/// A global plugin `name` whose server `local` is owed a key: `env` is the
/// variable, `label` what the key is called and `url` where to get it.
pub(crate) fn keyed_plugin(name: &str, description: &str, env: &str, label: &str, url: &str) {
    global_plugin(name, description);
    let dir = crate::live::process_home().join("plugins").join(name);
    let schema = "https://agent-plugins.org/schemas/1.0.0";
    std::fs::write(
        dir.join("mcp.json"),
        format!(
            r#"{{"$schema":"{schema}/mcp.schema.json","mcpServers":{{
                "local":{{"type":"stdio","command":"npx","args":["-y","some-mcp.0.0"]}}}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        format!(
            r#"{{"protocol":1,"secrets":[{{"server":"local","env":"{env}","label":"{label}","url":"{url}"}}]}}"#
        ),
    )
    .unwrap();
}

/// The Plugins board with keys: two plugins whose servers are owed one, both
/// opened. `lulu-exa` has its key kept (`Set` under its box, with **Forget**
/// beside it), `lulu-tavily` has none (its row's pill says `Needs key`, and
/// under its box `Missing`, in `err`, and where to get one). The key is on
/// neither.
pub(crate) fn plugins_keys_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    use agent::credentials::SecretString;

    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    plugins_home();
    keyed_plugin(
        "lulu-exa",
        "Search the web with Exa's own MCP server",
        "EXA_API_KEY",
        "Exa API key",
        "https://dashboard.exa.ai/api-keys",
    );
    keyed_plugin(
        "lulu-tavily",
        "Search the web with Tavily's own MCP server",
        "TAVILY_API_KEY",
        "Tavily API key",
        "https://app.tavily.com",
    );
    registry_says(
        &mut cx,
        Ok(lulu_sdk::capabilities::plugins::registry::Index::default()),
    );
    let rig = named_rig(&mut cx);
    rig.saver
        .credentials()
        .set(
            "mcp:lulu-exa/local:EXA_API_KEY",
            &SecretString::from("exa-board-key-0123456789".to_string()),
        )
        .unwrap();
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    for at in 0..2_u32 {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.click(("plugin", at), cx);
        })
        .unwrap();
        rig.frame(&mut cx);
    }
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    // What the board shows, said once each: the plugin whose key is missing
    // wears the pill and the other none; each empty box names its key, and
    // the line under it says the key's state in a word.
    {
        use crate::boards::has;
        use crate::sidebar::label_of;
        assert!(
            !has(&mut cx, rig.handle, ("plugin-pill", 0_usize)),
            "lulu-exa has its key"
        );
        assert_eq!(
            label_of(&mut cx, rig.handle, ("plugin-pill", 1_usize)),
            "Needs key"
        );
        // Each says which variable its server names, before anything reads it.
        for at in [0_usize, 1] {
            assert!(
                has(&mut cx, rig.handle, ("plugin-asks-for", at * 100)),
                "plugin {at} says which key it asks for"
            );
        }
        let settings = cx.update(|cx| settings::current(cx).unwrap());
        for (account, label, note) in [
            (
                "mcp:lulu-exa/local:EXA_API_KEY",
                "Exa API key",
                "Set · Get a key at dashboard.exa.ai",
            ),
            (
                "mcp:lulu-tavily/local:TAVILY_API_KEY",
                "Tavily API key",
                "Missing · Get a key at app.tavily.com",
            ),
        ] {
            let shown = cx.update(|cx| {
                settings
                    .read(cx)
                    .placeholder_of(&format!("i.key:{account}"))
            });
            assert_eq!(shown.as_deref(), Some(label), "{account}");
            let field: gpui_kit::ElementId = (
                gpui_kit::ElementId::from("server-key"),
                format!("key:{account}"),
            )
                .into();
            assert_eq!(label_of(&mut cx, rig.handle, (field, "note")), note);
        }
        let forget = |account: &str| -> gpui_kit::ElementId {
            (
                gpui_kit::ElementId::from("server-key-forget"),
                format!("key:{account}"),
            )
                .into()
        };
        assert!(has(
            &mut cx,
            rig.handle,
            forget("mcp:lulu-exa/local:EXA_API_KEY")
        ));
        assert!(
            !has(
                &mut cx,
                rig.handle,
                forget("mcp:lulu-tavily/local:TAVILY_API_KEY")
            ),
            "nothing to forget"
        );
    }
    let image = cx
        .capture_screenshot(rig.handle.into())
        .expect("Metal rendering");
    crate::golden::record(&image, out, &crate::golden::named("app-plugins-keys", dark));
    // Take the two plugins out of the Lulu home again: the boards after this
    // one read it too.
    plugins_home();
}

/// The composer's Add menu on a window with an agent behind it: a plugin's
/// switch in its Plugins submenu writes the user's config, as the page's
/// switch does, and `Manage plugins…` closes the menu and opens Settings on
/// Plugins.
pub(crate) fn the_add_menus_plugins_reach_the_file_and_settings(mut cx: HeadlessAppContext) {
    plugins_home();
    global_plugin(
        "session-notes",
        "Keeps a running summary of the session in a file",
    );
    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
    let entries = lulu_sdk::capabilities::plugins::sheet::entries(
        &rig.saver.config(),
        std::slice::from_ref(&folder),
    );
    let row = format!(
        "plugins-row-plugin:{}",
        entries
            .iter()
            .find(|entry| entry.name == "session-notes")
            .unwrap()
            .dir
            .display()
    );
    let click = |cx: &mut HeadlessAppContext, id: String| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            window.click(gpui_kit::SharedString::from(id), cx);
        })
        .unwrap();
        rig.frame(cx);
    };
    let off = || {
        use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;
        rig.saver.config().plugins_off().len()
    };

    click(&mut cx, "composer-add".to_string());
    click(&mut cx, "popover-row-add-plugins".to_string());
    assert_eq!(off(), 0);
    click(&mut cx, row.clone());
    assert_eq!(off(), 1, "the switch is written to the config");
    click(&mut cx, row);
    assert_eq!(off(), 0, "and back");

    // Skills the same way: its submenu in Plugins' place, a switch written
    // to the config, and `Manage skills…` opening Settings on Skills.
    let skill_dir = crate::live::process_home().join("skills/menu-notes");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: menu-notes\ndescription: Notes from the menu\n---\nBody\n",
    )
    .unwrap();
    let config = rig.saver.config();
    let roots = lulu_sdk::capabilities::plugins::session_skill_roots(
        &config,
        std::slice::from_ref(&folder),
    );
    let skill = capability_skills::sheet::entries(
        &config,
        config.profile(),
        std::slice::from_ref(&folder),
        &roots,
    )
    .into_iter()
    .find(|entry| entry.skill.name == "menu-notes")
    .unwrap();
    let skills_off = || {
        use capability_skills::SkillsConfigExt as _;
        rig.saver.config().skills_off().len()
    };
    click(&mut cx, "popover-row-add-skills".to_string());
    assert_eq!(skills_off(), 0);
    click(&mut cx, format!("skills-row-skill:{}", skill.id()));
    assert_eq!(
        skills_off(),
        1,
        "the skill's switch is written to the config"
    );
    click(&mut cx, "skills-row-manage-skills".to_string());
    rig.frame(&mut cx);
    assert_eq!(
        cx.update(|cx| settings::current(cx).map(|sheet| sheet.read(cx).section())),
        Some(NavSection::Skills),
        "Manage skills… opens Settings on Skills"
    );
    rig.press(&mut cx, "escape");
    assert!(!rig.settings_up(&mut cx));

    click(&mut cx, "composer-add".to_string());
    click(&mut cx, "popover-row-add-plugins".to_string());
    click(&mut cx, "plugins-row-manage-plugins".to_string());
    rig.frame(&mut cx);
    assert!(rig.settings_up(&mut cx), "Manage plugins… opens Settings");
    assert_eq!(
        cx.update(|cx| settings::current(cx).unwrap().read(cx).section()),
        NavSection::Plugins
    );
    cx.update(|cx| {
        assert!(
            !rig.session_view.read(cx).add_menu_open(),
            "the menu is gone"
        );
    });
    // Take the plugin and the skill out of the Lulu home again, and the
    // skills folder if the skill made it: the flows after this one read it.
    plugins_home();
    std::fs::remove_dir_all(&skill_dir).ok();
    if let Some(skills) = skill_dir.parent() {
        std::fs::remove_dir(skills).ok();
    }
}
