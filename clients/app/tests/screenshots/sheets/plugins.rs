//! The Plugins page: managing, a crowded or empty page, adding, and a plugin's MCP servers.

use super::*;

/// `/plugins` opens Settings on Plugins, where the session's plugins are
/// managed: Trust pins an untrusted one, a switch turns one off in the config,
/// `/plugins remove` asks on the plugin's row before its folder goes (Keep
/// keeps it), Uninstall on an opened row removes one at once, `/plugins
/// <text>` searches the sheet, and what the window wrote
/// is what the plugins capability's rows (the terminal's and the editor's
/// too) read next.
pub(super) fn plugins_are_managed_in_settings(mut cx: HeadlessAppContext) {
    use lulu_sdk::capabilities::plugins::sheet;
    use lulu_sdk::capabilities::plugins::{PluginState, PluginsConfigExt as _};

    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = rig(&mut cx);
    let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
    let [redact, guard, turn_log] = three_plugins(&folder);
    let typed = |cx: &mut HeadlessAppContext, line: &str| {
        cx.update_window(rig.handle.into(), |_, window, cx| {
            rig.session_view.update(cx, |session_view, cx| {
                session_view.set_composer_text(line, window, cx);
            });
        })
        .unwrap();
        rig.press(cx, "enter");
        rig.frame(cx);
        rig.frame(cx);
    };
    let found = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    let click = |cx: &mut HeadlessAppContext, id: (&'static str, usize)| {
        cx.update_window(rig.handle.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        rig.frame(cx);
    };
    let rows = || sheet::entries(&rig.saver.config(), std::slice::from_ref(&folder));

    typed(&mut cx, "/plugins");
    assert!(rig.settings_up(&mut cx), "/plugins opens Settings");
    assert_eq!(
        cx.update(|cx| settings::current(cx).unwrap().read(cx).section()),
        NavSection::Plugins
    );
    // Every project plugin is listed, closed; a click on its row opens it,
    // and none of them is trusted yet, so each has its Trust and, beside its
    // switch, Uninstall.
    for at in 0..3 {
        assert!(found(&mut cx, ("plugin", at)), "plugin {at} is listed");
        assert!(
            !found(&mut cx, ("plugin-uninstall", at)),
            "{at} shows its actions only when opened"
        );
        click(&mut cx, ("plugin", at));
        assert!(
            found(&mut cx, ("plugin-uninstall", at)),
            "{at} can be uninstalled"
        );
        assert!(found(&mut cx, ("plugin-trust", at)), "{at} asks for trust");
        assert!(
            found(&mut cx, ("plugin-pill", at)),
            "{at} says it asks before it loads"
        );
    }
    assert!(
        found(&mut cx, ("plugin-hook", 0)),
        "its first hook is a line under redact-paths"
    );
    // The registry offers the two plugins that are not installed, each with
    // its Install button (`redact-paths` is installed, so it is not offered).
    assert!(
        found(&mut cx, ("plugin-install", 0)),
        "lulu-chrome is offered"
    );
    assert!(found(&mut cx, ("plugin-install", 1)), "lulu-playwright too");
    assert!(
        !found(&mut cx, ("plugin-install", 2)),
        "an installed plugin is not offered"
    );
    assert!(rows()
        .iter()
        .all(|entry| entry.state == PluginState::Untrusted));

    // redact-paths (the first) is trusted, and the row reads Untrust.
    trust_the_first_plugin(&mut cx, &rig);
    assert_eq!(rows()[0].state, PluginState::On);

    // The switch turns it off in the config, which every frontend reads.
    click(&mut cx, ("plugin-switch", 0));
    {
        let off = rig.saver.config().plugins_off();
        assert!(off.contains(&redact.display().to_string()), "{off:?}");
    }
    assert_eq!(rows()[0].state, PluginState::Off);
    click(&mut cx, ("plugin-switch", 0));
    assert!(rig.saver.config().plugins_off().is_empty());

    // `/plugins remove shell-guard` asks on its row: Keep keeps it, Remove
    // deletes its folder; Uninstall on a row is the answer itself.
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/plugins remove shell-guard");
    assert!(found(&mut cx, ("plugin-asking", 1)), "asked on the row");
    assert!(guard.exists(), "nothing happens until you answer");
    click(&mut cx, ("plugin-remove-keep", 1));
    assert!(
        !found(&mut cx, ("plugin-asking", 1)),
        "Keep ends the question"
    );
    assert!(guard.exists());
    rig.press(&mut cx, "escape");
    typed(&mut cx, "/plugins remove shell-guard");
    click(&mut cx, ("plugin-remove-yes", 1));
    assert!(!guard.exists(), "its folder is gone");
    assert!(turn_log.exists() && redact.exists());
    assert_eq!(rows().len(), 2);
    // Uninstall on redact-paths' opened row removes it at once, without a
    // question.
    click(&mut cx, ("plugin", 0));
    click(&mut cx, ("plugin-uninstall", 0));
    assert!(!found(&mut cx, ("plugin-asking", 0)), "nothing is asked");
    assert!(!redact.exists(), "redact-paths' folder is gone");
    assert!(turn_log.exists());
    assert_eq!(rows().len(), 1);

    // `/plugins <text>` searches the sheet for the plugin it names.
    // (The first `esc` leaves the sheet's field, the next closes it.)
    for _ in 0..3 {
        if !rig.up(&mut cx) {
            break;
        }
        rig.press(&mut cx, "escape");
    }
    assert!(!rig.up(&mut cx), "the sheet is closed");
    typed(&mut cx, "/plugins turn");
    let hits = cx.update(|cx| settings::current(cx).unwrap().read(cx).found());
    assert_eq!(
        hits.first().map(|hit| hit.row.as_str()),
        Some("turn-log"),
        "{:?}",
        hits.iter().map(|hit| &hit.row).collect::<Vec<_>>()
    );
    // Leave the Lulu home with no plugin: the flows after this one read it.
    plugins_home();
}

/// Trust lists the first plugin on its row and asks: a yes pins it.
fn trust_the_first_plugin(cx: &mut HeadlessAppContext, rig: &Rig) {
    use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;

    press_on(cx, rig, ("plugin-trust", 0_usize).into());
    let asks = shows(cx, rig, ("plugin-trust-question", 0_usize).into());
    assert!(asks, "it asks");
    assert!(rig.saver.config().plugins_trusted_pins().is_empty());
    press_on(cx, rig, ("plugin-trust-yes", 0_usize).into());
    assert_eq!(rig.saver.config().plugins_trusted_pins().len(), 1);
}

/// A crowded Plugins page keeps each plugin's lines apart: a dozen plugins
/// with long descriptions, hooks, a refused entry and findings. Every plugin's
/// row and the labelled lines of its card follow each other down the page
/// without overlapping, whatever the window's width.
pub(super) fn a_crowded_plugins_page_keeps_its_lines_apart(mut cx: HeadlessAppContext) {
    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    for width in [1280., 800.] {
        let rig = rig(&mut cx);
        let folder = cx.update(|cx| rig.session_view.read(cx).folder().to_path_buf());
        crowd_the_page(&folder);
        open_every_plugin(&mut cx, &rig, width);
        let previous_bottom = plugins_keep_apart(&mut cx, &rig, width);
        let previous_bottom = Some(the_rejected_folder_says_why(
            &mut cx,
            &rig,
            width,
            previous_bottom,
        ));
        offers_follow_the_plugins(&mut cx, &rig, width, previous_bottom);
    }
    // Leave the Lulu home with no plugin: the flows after this one read it.
    plugins_home();
}

/// Twelve plugins in `folder`'s plugin folder with long descriptions, hooks
/// (every third with a refused entry) and a long command line, and a folder
/// the loader rejects.
fn crowd_the_page(folder: &Path) {
    for n in 0..12 {
        let hooks = if n % 3 == 0 {
            // A refused gate: an unknown field.
            r#"{"protocol":1,"hooks":{"before_tool":{"command":["./dev.lulu/gate"],"nope":1},"after_tool":{"command":["./dev.lulu/x"],"matcher":"mcp_jira/.*"}}}"#
        } else {
            r#"{"protocol":1,"hooks":{"before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash|write|edit|read|text_search|list_files"},"after_turn":{"command":["./dev.lulu/log"],"async":true}}}"#
        };
        let dir = project_plugin(
            folder,
            &format!("plugin-{n:02}"),
            "A plugin whose description runs long enough to wrap onto a second line in a narrow window, as people write them",
            hooks,
        );
        // A server whose command line is longer than a narrow card.
        std::fs::write(
            dir.join("mcp.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{
                "browser":{"type":"stdio","command":"npx","args":["-y","browser-mcp@1.2.0","--user-data-dir=${PLUGIN_DATA}/profile","--no-usage-statistics","--no-performance-crux","--chrome-arg=--force-webrtc-ip-handling-policy=disable_non_proxied_udp"]}}}"#,
        )
        .unwrap();
    }
    // A folder the loader rejects: no switch, and a reason longer than
    // its row's one line.
    let broken = folder.join(".lulu/plugins/zz-broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("plugin.json"), "{ not json").unwrap();
}

/// The window `width` wide, on the Plugins page with every plugin opened.
fn open_every_plugin(cx: &mut HeadlessAppContext, rig: &Rig, width: f32) {
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.resize(size(px(width), px(820.)));
    })
    .unwrap();
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(cx);
    rig.frame(cx);
    // Every plugin opened, to measure its lines.
    cx.update(|cx| {
        let sheet = settings::current(cx).unwrap();
        sheet.update(cx, settings::SettingsSheet::open_all_plugins);
    });
    rig.frame(cx);
}

/// Each plugin's row and the labelled lines of its card follow each other
/// down the page, one gap from the card before. Gives the last card's bottom.
fn plugins_keep_apart(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    width: f32,
) -> Option<gpui_kit::Pixels> {
    use crate::sidebar::bounds_of;

    let mut previous_bottom = None;
    for n in 0..12_usize {
        let row = bounds_of(cx, rig.handle, ("plugin", n));
        let detail = bounds_of(cx, rig.handle, ("plugin-detail", n));
        let first = bounds_of(cx, rig.handle, ("plugin-hook", n * 100));
        let server = bounds_of(cx, rig.handle, ("plugin-server", n * 100));
        let parts = bounds_of(cx, rig.handle, ("plugin-parts", n));
        let folder = bounds_of(cx, rig.handle, ("plugin-folder", n));
        let uninstall = bounds_of(cx, rig.handle, ("plugin-uninstall", n));
        assert!(
            row.bottom() <= detail.top() + px(1.),
            "{width}: plugin {n}: its lines overlap its row"
        );
        // Its labelled lines follow each other down the card: Hooks,
        // Runs, Contains, Folder.
        assert!(
            detail.top() <= first.top() && first.bottom() <= server.top() + px(1.),
            "{width}: plugin {n}: its server overlaps its hooks"
        );
        assert!(
            server.bottom() <= parts.top() + px(1.),
            "{width}: plugin {n}: its parts overlap its server"
        );
        // A long command line wraps inside the card, and Uninstall stays
        // in its row.
        assert!(
            server.right() <= detail.right() + px(1.) && server.left() == parts.left(),
            "{width}: plugin {n}: its command line runs out of its card"
        );
        assert!(
            uninstall.left() >= row.left()
                && uninstall.right() <= row.right()
                && uninstall.top() >= row.top()
                && uninstall.bottom() <= row.bottom(),
            "{width}: plugin {n}: Uninstall is outside its row"
        );
        assert!(
            parts.bottom() <= folder.top() + px(1.),
            "{width}: plugin {n}: its folder overlaps its parts"
        );
        assert!(
            folder.bottom() <= detail.bottom() + px(1.),
            "{width}: plugin {n}: its folder runs out of its card"
        );
        // The values start in one column, right of the labels.
        assert!(
            first.left() == parts.left() && parts.left() == folder.left(),
            "{width}: plugin {n}: its lines do not share a column"
        );
        // Two opened cards stand one gap apart, as closed rows do: under
        // its detail the card's 12 px padding and its edge, the gap, then
        // the next card's edge over its row.
        if let Some(bottom) = previous_bottom {
            assert_eq!(
                row.top() - bottom,
                px(12. + 1. + settings::plugins::ROW_GAP + 1.),
                "{width}: plugin {n} is not one gap from the card before it"
            );
        }
        previous_bottom = Some(detail.bottom());
    }
    previous_bottom
}

/// The rejected folder is last: its card says why in full, on a line of its
/// own that wraps inside the card. Gives the card's bottom.
fn the_rejected_folder_says_why(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    width: f32,
    previous_bottom: Option<gpui_kit::Pixels>,
) -> gpui_kit::Pixels {
    use crate::sidebar::{bounds_of, label_of};

    let row = bounds_of(cx, rig.handle, ("plugin", 12_usize));
    let detail = bounds_of(cx, rig.handle, ("plugin-detail", 12_usize));
    let state = bounds_of(cx, rig.handle, ("plugin-state", 12_usize));
    assert!(row.top() >= previous_bottom.unwrap(), "{width}: zz-broken");
    assert!(
        state.top() >= row.bottom() - px(1.)
            && state.right() <= detail.right() + px(1.)
            && state.bottom() <= detail.bottom(),
        "{width}: zz-broken: its reason is not inside its card"
    );
    let why = label_of(cx, rig.handle, ("plugin-state", 12_usize));
    assert!(why.starts_with("Not supported: "), "{why}");
    assert!(
        !crate::boards::has(cx, rig.handle, ("plugin-switch", 12_usize)),
        "a rejected folder has no switch"
    );
    detail.bottom()
}

/// The registry's rows follow the last plugin, one under the other,
/// each inside the window.
fn offers_follow_the_plugins(
    cx: &mut HeadlessAppContext,
    rig: &Rig,
    width: f32,
    mut previous_bottom: Option<gpui_kit::Pixels>,
) {
    use crate::sidebar::bounds_of;

    for n in 0..2_u32 {
        let offer = bounds_of(cx, rig.handle, ("plugin-offer", n));
        let install = bounds_of(cx, rig.handle, ("plugin-install", n));
        assert!(
            offer.top() >= previous_bottom.unwrap(),
            "{width}: offer {n} starts above the last plugin's end"
        );
        assert!(
            install.right() <= offer.right() && install.left() > offer.left(),
            "{width}: offer {n}'s Install is inside its row"
        );
        previous_bottom = Some(offer.bottom());
    }
}

/// With no plugin at all the page says so, and the registry's plugins are
/// there to install.
pub(super) fn an_empty_plugins_page_points_at_the_registry(mut cx: HeadlessAppContext) {
    plugins_home();
    registry_says(&mut cx, Ok(registry_index()));
    let rig = rig(&mut cx);
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let found = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        cx.update_window(rig.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    assert!(found(&mut cx, "plugins-none".into()), "the empty line");
    assert!(!found(&mut cx, ("plugin", 0_u32).into()), "no plugin row");
    for n in 0..3_u32 {
        assert!(
            found(&mut cx, ("plugin-install", n).into()),
            "offer {n} has an Install"
        );
    }
}

/// The registry failing says why in one line and Refresh asks again; a
/// plugin added from the Add panel (a folder here: nothing touches the
/// network) lands in the Global folder, is reported, and moves into the list.
pub(super) fn plugins_are_added_from_the_page(mut cx: HeadlessAppContext) {
    let home = plugins_home();
    registry_says(&mut cx, Err("no route to host".to_owned()));
    let rig = rig(&mut cx);
    cx.update(|cx| settings::open_plugins("", cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    the_registry_failing_says_why(&mut cx, &rig);
    the_menu_hangs_under_the_split_button(&mut cx, &rig);
    new_plugin_makes_one_to_write(&mut cx, &rig, &home);
    the_add_panel_refuses_what_is_not_there(&mut cx, &rig);
    a_folder_is_installed_globally(&mut cx, &rig, &home);
    // Leave the Lulu home with no plugin: the flows after this one read it.
    plugins_home();
}

/// The registry could not be read: one line says why, Refresh asks again.
fn the_registry_failing_says_why(cx: &mut HeadlessAppContext, rig: &Rig) {
    assert!(shows(cx, rig, "plugins-registry-failed".into()));
    assert!(!shows(cx, rig, ("plugin-install", 0_u32).into()));
    registry_says(cx, Ok(registry_index()));
    press_on(cx, rig, "plugins-refresh".into());
    assert!(!shows(cx, rig, "plugins-registry-failed".into()));
    assert!(
        shows(cx, rig, ("plugin-install", 0_u32).into()),
        "Refresh asked again"
    );
}

/// The chevron opens the menu under the split button, right edges aligned
/// (it opens leftwards, inside the page); the chevron again closes it, and
/// so does `esc`.
fn the_menu_hangs_under_the_split_button(cx: &mut HeadlessAppContext, rig: &Rig) {
    press_on(cx, rig, "plugins-add-menu".into());
    assert!(shows(cx, rig, "plugins-new".into()), "New plugin…");
    assert!(shows(cx, rig, "plugins-open-folder".into()));
    let chevron = crate::sidebar::bounds_of(cx, rig.handle, "plugins-add-menu");
    let menu = crate::sidebar::bounds_of(cx, rig.handle, "plugins-menu");
    assert!(
        (menu.right() - chevron.right()).abs() < px(1.),
        "the menu's right edge {:?} is the button's {:?}",
        menu.right(),
        chevron.right()
    );
    assert!(
        menu.top() >= chevron.bottom() && menu.top() < chevron.bottom() + px(12.),
        "the menu hangs just under the button: {menu:?} under {chevron:?}"
    );
    press_on(cx, rig, "plugins-add-menu".into());
    assert!(
        !shows(cx, rig, "plugins-menu".into()),
        "a second click closes it"
    );
    press_on(cx, rig, "plugins-add-menu".into());
    assert!(
        shows(cx, rig, "plugins-menu".into()),
        "a third opens it again"
    );
    rig.press(cx, "escape");
    assert!(!shows(cx, rig, "plugins-menu".into()), "esc closes it");
    assert!(
        cx.update(|cx| settings::current(cx).is_some()),
        "and leaves the sheet open"
    );
}

/// New plugin… makes a plugin to write, in the Global folder, and opens
/// its row (the file manager is not started).
fn new_plugin_makes_one_to_write(cx: &mut HeadlessAppContext, rig: &Rig, home: &Path) {
    press_on(cx, rig, "plugins-add-menu".into());
    press_on(cx, rig, "plugins-new".into());
    assert!(shows(cx, rig, "plugins-new-panel".into()));
    assert!(!shows(cx, rig, "plugins-new".into()), "the menu closed");
    let input = cx
        .update(|cx| {
            settings::current(cx)
                .unwrap()
                .read(cx)
                .input_of(settings::plugins::NEW_KEY)
        })
        .expect("the New panel draws its box");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| state.set_value("fresh-start", window, cx));
    })
    .unwrap();
    press_on(cx, rig, "plugins-create".into());
    assert!(home.join("plugins/fresh-start/plugin.json").exists());
    assert!(!shows(cx, rig, "plugins-new-panel".into()), "it closes");
    assert!(
        shows(cx, rig, ("plugin-folder", 0_u32).into()),
        "the new plugin's row is open"
    );
}

/// The face of the split button opens the Add panel, and something that is
/// not there is refused, in the report.
fn the_add_panel_refuses_what_is_not_there(cx: &mut HeadlessAppContext, rig: &Rig) {
    assert!(!shows(cx, rig, "plugins-add-panel".into()));
    press_on(cx, rig, "plugins-add".into());
    assert!(shows(cx, rig, "plugins-add-panel".into()));

    // Something that is not there is refused, in the report.
    type_into_add(cx, rig, "/definitely/not/here/some-plugin");
    press_on(cx, rig, "plugins-install".into());
    assert!(
        waits_for(cx, rig, ("plugin-report", 0_u32).into()),
        "refusal reported"
    );
}

/// A folder is installed globally, reported, and listed: **Install** shows
/// what it would do first, **Cancel** and `esc` let that go, and the
/// **Install** under the plan installs it.
fn a_folder_is_installed_globally(cx: &mut HeadlessAppContext, rig: &Rig, home: &Path) {
    use lulu_sdk::capabilities::plugins::sheet;

    let source = tempfile::tempdir().unwrap();
    let dir = project_plugin(
        source.path(),
        "folder-made",
        "Made in a folder",
        r#"{"protocol":1,"hooks":{}}"#,
    );
    type_into_add(cx, rig, &dir.display().to_string());
    let installed = home.join("plugins/folder-made/plugin.json");
    for let_go in ["cancel", "escape"] {
        press_on(cx, rig, "plugins-install".into());
        assert!(waits_for(cx, rig, "plugin-plan".into()), "a plan first");
        assert!(!installed.exists(), "nothing is installed before a yes");
        if let_go == "cancel" {
            press_on(cx, rig, "plugin-plan-cancel".into());
        } else {
            rig.press(cx, "escape");
        }
        assert!(!shows(cx, rig, "plugin-plan".into()), "{let_go}");
        assert!(!installed.exists(), "{let_go}");
    }
    press_on(cx, rig, "plugins-install".into());
    assert!(waits_for(cx, rig, "plugin-plan".into()), "a plan first");
    press_on(cx, rig, "plugin-plan-install".into());
    for _ in 0..500 {
        rig.frame(cx);
        if home.join("plugins/folder-made/plugin.json").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(home.join("plugins/folder-made/plugin.json").exists());
    assert!(
        waits_for(cx, rig, ("plugin", 0_u32).into()),
        "the installed plugin is listed"
    );
    let entries = sheet::entries(&rig.saver.config(), &[]);
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|entry| entry.name == "folder-made"));
    assert!(
        shows(cx, rig, ("plugin-report", 0_u32).into()),
        "its report"
    );
}

/// Whether the window draws `id`.
fn shows(cx: &mut HeadlessAppContext, rig: &Rig, id: gpui_kit::ElementId) -> bool {
    cx.update_window(rig.handle.into(), |_, window, _| {
        window.try_find(id).is_some()
    })
    .unwrap()
}

/// Click `id`, then draw a frame.
pub(super) fn press_on(cx: &mut HeadlessAppContext, rig: &Rig, id: gpui_kit::ElementId) {
    cx.update_window(rig.handle.into(), |_, window, cx| window.click(id, cx))
        .unwrap();
    rig.frame(cx);
}

/// Draw frames until the window draws `id`, for ten seconds at most: whether
/// it did.
pub(super) fn waits_for(cx: &mut HeadlessAppContext, rig: &Rig, id: gpui_kit::ElementId) -> bool {
    for _ in 0..500 {
        rig.frame(cx);
        if shows(cx, rig, id.clone()) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// Type `text` into the Add panel's box.
pub(super) fn type_into_add(cx: &mut HeadlessAppContext, rig: &Rig, text: &str) {
    let input = cx
        .update(|cx| {
            settings::current(cx)
                .unwrap()
                .read(cx)
                .input_of(settings::plugins::ADD_KEY)
        })
        .expect("the Add panel draws its box");
    cx.update_window(rig.handle.into(), |_, window, cx| {
        input.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    })
    .unwrap();
}

/// A global plugin `lulu-exa` with a main server (named like the plugin) and
/// a second, each owed a key.
fn main_server_plugin() {
    global_plugin("lulu-exa", "Search the web with Exa");
    let dir = crate::live::process_home().join("plugins/lulu-exa");
    let schema = "https://agent-plugins.org/schemas/1.0.0";
    std::fs::write(
        dir.join("mcp.json"),
        format!(
            r#"{{"$schema":"{schema}/mcp.schema.json","mcpServers":{{
                "lulu-exa":{{"type":"stdio","command":"npx","args":["-y","some-mcp.0.0"]}},
                "other":{{"type":"stdio","command":"npx","args":["-y","some-mcp.0.0"]}}}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        r#"{"protocol":1,"secrets":[
            {"server":"lulu-exa","env":"EXA_API_KEY","label":"Exa API key"},
            {"server":"other","env":"OTHER_API_KEY","label":"Other API key"}]}"#,
    )
    .unwrap();
}

/// Settings › MCP servers reads a server as the transcript and `/status` do:
/// a plugin's main server (named like its plugin) by the plugin's name, its
/// other server by `plugin/server`; and, once the user configures a server
/// of the plugin's name, which keeps it, the plugin's main server by
/// `plugin/plugin`. What a row opens and the keys it holds stay the id's.
pub(crate) fn mcp_reads_a_plugins_servers_by_the_name_the_model_is_shown(
    mut cx: HeadlessAppContext,
) {
    use crate::sidebar::label_of;

    plugins_home();
    main_server_plugin();
    registry_says(
        &mut cx,
        Ok(lulu_sdk::capabilities::plugins::registry::Index::default()),
    );
    let rig = rig(&mut cx);
    cx.update(|cx| settings::open(Show::section(NavSection::Mcp), cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let row = |cx: &mut HeadlessAppContext, at: usize| label_of(cx, rig.handle, ("mcp-server", at));
    assert_eq!(row(&mut cx, 0), "lulu-exa", "the plugin's main server");
    assert_eq!(row(&mut cx, 1), "lulu-exa/other");

    // Opening the main server's row opens its keys: the box is the id's account.
    cx.update_window(rig.handle.into(), |_, window, cx| {
        window.click(("mcp-server", 0usize), cx);
    })
    .unwrap();
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    let settings_sheet = cx.update(|cx| settings::current(cx).unwrap());
    let shown = cx.update(|cx| {
        settings_sheet
            .read(cx)
            .placeholder_of("i.key:mcp:lulu-exa/lulu-exa:EXA_API_KEY")
    });
    assert_eq!(shown.as_deref(), Some("Paste the key"));

    // The user's server of the plugin's name keeps it.
    rig.saver.with_docs(|cfg, global, writer| {
        let id = agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::STDIO);
        agent::mcp_config::save_field(
            &id,
            agent::mcp_config::ServerField::Name,
            "lulu-exa",
            cfg,
            global,
            writer,
        )
        .unwrap();
    });
    cx.update(|cx| settings::open(Show::section(NavSection::Mcp), cx));
    rig.frame(&mut cx);
    rig.frame(&mut cx);
    assert_eq!(row(&mut cx, 0), "lulu-exa", "the user's server");
    assert_eq!(
        row(&mut cx, 1),
        "lulu-exa/lulu-exa",
        "the plugin's main server, displaced"
    );
    assert_eq!(row(&mut cx, 2), "lulu-exa/other");
    // Leave the Lulu home with no plugin: the flows after this one read it.
    plugins_home();
}
