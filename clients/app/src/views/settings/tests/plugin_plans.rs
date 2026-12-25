//! A plan on the Plugins page holds what was fetched only while it is shown:
//! **Cancel**, `esc`, its panel or the sheet closed, another page, another
//! session in front and another install each let it go, and **Install** under
//! it installs it.

use std::collections::HashMap;
use std::path::PathBuf;

use lulu_sdk::capabilities::plugins::install::{self, PrepareRequest, Prepared};
use lulu_sdk::capabilities::plugins::ops::Command as PluginsCommand;
use lulu_sdk::capabilities::plugins::{Roots, Scope, Source};

use super::front::{bring, over_the_second};
use super::*;

/// The plugin `alpha` in a folder, and a home of its own to install it into.
struct Alpha {
    tmp: tempfile::TempDir,
}

impl Alpha {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("alpha");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"alpha","version":"1.0.0","description":"d"}"#,
        )
        .unwrap();
        Self { tmp }
    }

    fn roots(&self) -> Roots {
        Roots::in_storage(&agent::StorageDirs::at(self.tmp.path().join("home")), &[])
    }

    /// It, fetched and read, waiting for a yes.
    fn prepared(&self) -> Prepared {
        let (roots, source) = (self.roots(), Source::Path(self.tmp.path().join("alpha")));
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(install::prepare(PrepareRequest {
                source: &source,
                registry: "",
                roots: &roots,
                scope: Scope::Global,
                force: false,
                sandbox: None,
                pins: &HashMap::new(),
            }))
            .unwrap()
    }

    /// What is in the plugin folder of the home: the fetched copies and the
    /// installed plugin.
    fn in_the_plugin_folder(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.tmp.path().join("home/plugins"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    }
}

/// The sheet on Plugins with the Add panel open and showing `alpha`'s plan.
fn asking(cx: &mut TestAppContext, alpha: &Alpha) -> Sheet {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Plugins);
    sheet.click(cx, "plugins-add");
    show(&sheet, cx, alpha, None);
    assert!(has(&sheet, cx, "plugin-plan"), "the plan is drawn");
    assert_eq!(alpha.in_the_plugin_folder().len(), 1, "the fetched copy");
    sheet
}

fn show(sheet: &Sheet, cx: &mut TestAppContext, alpha: &Alpha, offered: Option<&str>) {
    let prepared = alpha.prepared();
    sheet.update(cx, |settings, _, cx| {
        settings.show_plan(offered, prepared, cx);
    });
}

fn has(sheet: &Sheet, cx: &mut TestAppContext, id: &'static str) -> bool {
    cx.update_window(sheet.opened.window.into(), |_, window, _| {
        gpui_kit::test::TestWindowExt::try_find(window, id).is_some()
    })
    .unwrap()
}

#[gpui::test]
fn cancel_and_esc_let_the_plan_and_its_copy_go(cx: &mut TestAppContext) {
    let alpha = Alpha::new();
    let sheet = asking(cx, &alpha);
    sheet.click(cx, "plugin-plan-cancel");
    assert!(!has(&sheet, cx, "plugin-plan"));
    assert_eq!(alpha.in_the_plugin_folder(), Vec::<PathBuf>::new());

    show(&sheet, cx, &alpha, None);
    sheet.update(cx, SettingsSheet::escape);
    assert!(!has(&sheet, cx, "plugin-plan"));
    assert_eq!(alpha.in_the_plugin_folder(), Vec::<PathBuf>::new());
    assert!(
        cx.update(|cx| sheet.opened.shell.read(cx).sheet_open()),
        "esc answered the plan, not the sheet"
    );
}

#[gpui::test]
fn closing_the_panel_lets_the_plan_go(cx: &mut TestAppContext) {
    let alpha = Alpha::new();
    let sheet = asking(cx, &alpha);
    for close in ["plugins-add-cancel", "plugins-add"] {
        if !has(&sheet, cx, "plugins-add-panel") {
            sheet.click(cx, "plugins-add");
            show(&sheet, cx, &alpha, None);
        }
        sheet.click(cx, close);
        assert!(!has(&sheet, cx, "plugins-add-panel"), "{close}");
        assert_eq!(
            alpha.in_the_plugin_folder(),
            Vec::<PathBuf>::new(),
            "{close}"
        );
    }
    // New plugin… takes the panel's place.
    sheet.click(cx, "plugins-add");
    show(&sheet, cx, &alpha, None);
    sheet.click(cx, "plugins-add-menu");
    sheet.click(cx, "plugins-new");
    assert!(has(&sheet, cx, "plugins-new-panel"));
    assert_eq!(alpha.in_the_plugin_folder(), Vec::<PathBuf>::new());
}

#[gpui::test]
fn leaving_the_page_or_the_sheet_lets_the_plan_go(cx: &mut TestAppContext) {
    let alpha = Alpha::new();
    let sheet = asking(cx, &alpha);
    sheet.go(cx, NavSection::Skills);
    assert_eq!(alpha.in_the_plugin_folder(), Vec::<PathBuf>::new());

    sheet.go(cx, NavSection::Plugins);
    show(&sheet, cx, &alpha, None);
    assert_eq!(alpha.in_the_plugin_folder().len(), 1);
    sheet.update(cx, SettingsSheet::close);
    assert_eq!(alpha.in_the_plugin_folder(), Vec::<PathBuf>::new());
}

#[gpui::test]
fn another_session_in_front_lets_the_plan_go(cx: &mut TestAppContext) {
    let alpha = Alpha::new();
    let sheet = over_the_second(
        cx,
        &[&[("s1", "first")], &[("s2", "second")]],
        &[(0, Some("s1")), (1, Some("s2"))],
        NavSection::Plugins,
    );
    show(&sheet, cx, &alpha, None);
    assert_eq!(alpha.in_the_plugin_folder().len(), 1);
    bring(&sheet, cx, 0);
    assert_eq!(alpha.in_the_plugin_folder(), Vec::<PathBuf>::new());
}

/// A second install takes the first one's place, and reading the registry
/// again lets a registry row's plan go.
#[gpui::test]
fn another_install_or_a_refresh_lets_the_plan_before_go(cx: &mut TestAppContext) {
    let alpha = Alpha::new();
    let sheet = asking(cx, &alpha);
    show(&sheet, cx, &alpha, Some("alpha"));
    assert_eq!(
        alpha.in_the_plugin_folder().len(),
        1,
        "one copy, the new one"
    );
    assert!(!has(&sheet, cx, "plugin-plan"), "not the Add panel's now");
    sheet.update(cx, |settings, _, cx| {
        settings.plugins_command(PluginsCommand::Reload, cx);
    });
    assert_eq!(alpha.in_the_plugin_folder(), Vec::<PathBuf>::new());
}

#[gpui::test]
fn install_under_the_plan_installs_what_it_shows(cx: &mut TestAppContext) {
    let alpha = Alpha::new();
    let sheet = asking(cx, &alpha);
    for id in ["plugin-plan-question", "plugin-plan-install"] {
        assert!(has(&sheet, cx, id), "{id}");
    }
    sheet.click(cx, "plugin-plan-install");
    let installed = alpha.tmp.path().join("home/plugins/alpha/plugin.json");
    // The install runs off the window's thread: wait for its report.
    for _ in 0..500 {
        settle(cx);
        if has(&sheet, cx, "plugins-report") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(has(&sheet, cx, "plugins-report"));
    assert!(installed.is_file());
    assert!(!has(&sheet, cx, "plugin-plan"));
    assert_eq!(alpha.in_the_plugin_folder().len(), 1, "no copy is left");
}
