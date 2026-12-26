//! A trust asked on the Plugins page lists on the plugin's row what would be
//! pinned: **Keep asking**, `esc`, another page and another session in front
//! each leave the plugin unpinned, and **Trust** pins it.

use std::sync::OnceLock;

use lulu_sdk::capabilities::plugins::ops::Command as PluginsCommand;
use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;

use super::front::{bring, over_the_second};
use super::*;

/// A Lulu home of this test process's own: a yes keeps what it listed there,
/// not in the developer's `~/.lulu`.
fn scratch_home() {
    static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
    let _ = agent::StorageDirs::set_lulu_home_override(home.path());
}

/// The sheet on Plugins over a session whose folder has the project plugin
/// `tidy-plugin`, asked about its trust.
fn asked(cx: &mut TestAppContext) -> Sheet {
    scratch_home();
    let sheet = over_the_second(
        cx,
        &[&[("s1", "first")], &[("s2", "second")]],
        &[(0, Some("s1")), (1, Some("s2"))],
        NavSection::Plugins,
    );
    let folder = cx.update(|cx| sheet.opened.sessions[1].read(cx).folder().to_path_buf());
    let plugin = folder.join(".lulu/plugins/tidy-plugin");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.json"),
        r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"tidy-plugin","description":"Tidies"}"#,
    )
    .unwrap();
    ask(&sheet, cx);
    sheet
}

fn ask(sheet: &Sheet, cx: &mut TestAppContext) {
    sheet.update(cx, |settings, _, cx| {
        settings.plugins.forget();
        settings.plugins_command(
            PluginsCommand::Trust {
                name: "tidy-plugin".to_string(),
                trust: true,
            },
            cx,
        );
    });
}

/// Whether the question is drawn on the first row.
fn asking(sheet: &Sheet, cx: &mut TestAppContext) -> bool {
    cx.update_window(sheet.opened.window.into(), |_, window, _| {
        gpui_kit::test::TestWindowExt::try_find(window, ("plugin-trust-question", 0_usize))
            .is_some()
    })
    .unwrap()
}

fn pins(sheet: &Sheet, cx: &mut TestAppContext) -> usize {
    sheet.read(cx, |settings, _| {
        settings.backend.saver.config().plugins_trusted_pins().len()
    })
}

#[gpui::test]
fn keep_asking_and_esc_pin_nothing(cx: &mut TestAppContext) {
    let sheet = asked(cx);
    assert!(asking(&sheet, cx));
    assert_eq!(pins(&sheet, cx), 0, "nothing is pinned before the answer");
    sheet.click(cx, ("plugin-trust-keep", 0_usize));
    assert!(!asking(&sheet, cx));

    ask(&sheet, cx);
    sheet.update(cx, SettingsSheet::escape);
    assert!(!asking(&sheet, cx));
    assert!(
        cx.update(|cx| sheet.opened.shell.read(cx).sheet_open()),
        "esc answered the question, not the sheet"
    );
    assert_eq!(pins(&sheet, cx), 0);
}

#[gpui::test]
fn another_page_and_another_session_withdraw_the_question(cx: &mut TestAppContext) {
    let sheet = asked(cx);
    sheet.go(cx, NavSection::Skills);
    sheet.go(cx, NavSection::Plugins);
    assert!(!asking(&sheet, cx));

    ask(&sheet, cx);
    bring(&sheet, cx, 0);
    bring(&sheet, cx, 1);
    assert!(!asking(&sheet, cx));
    assert_eq!(pins(&sheet, cx), 0);
}

#[gpui::test]
fn trust_under_the_list_pins_the_plugin(cx: &mut TestAppContext) {
    let sheet = asked(cx);
    sheet.click(cx, ("plugin-trust-yes", 0_usize));
    assert!(!asking(&sheet, cx));
    assert_eq!(pins(&sheet, cx), 1);
}
