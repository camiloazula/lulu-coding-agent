//! Settings and Help as a sheet over the main window (`app.md` §9.12, §10),
//! headless: how they open and close, that one replaces the other, that the
//! keys are the sheet's while it is up, and that closing leaves a field as
//! `esc` does. A question arriving under a sheet is `cards.rs`'s.

use crate::Settle as _;
use std::path::Path;

use agent::commands::Builtin;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{point, px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::help_sections::HelpSection;
use lulu_app::keymap::{Act, Do};
use lulu_app::nav_sections::NavSection;
use lulu_app::settings::Saver;
use lulu_app::views::help as help_sheet;
use lulu_app::views::settings::{self, Show};
use lulu_app::views::{Link, SessionView, Shell};

use super::settings::{backend, board_config};

#[path = "sheets/opening.rs"]
mod opening;
#[path = "sheets/plugin_boards.rs"]
mod plugin_boards;
#[path = "sheets/plugins.rs"]
mod plugins;
#[path = "sheets/skill_folders.rs"]
mod skill_folders;
#[path = "sheets/skills.rs"]
mod skills;
use opening::{
    a_field_in_hand_is_saved_when_the_sheet_closes, a_narrow_window_is_filled_by_the_sheet,
    a_rename_in_hand_does_not_take_the_keyboard_from_a_sheet, a_sheet_closes_four_ways,
    a_sheet_closes_the_overlays_of_the_session_first, a_sheet_closes_the_windows_transients_first,
    cmd_comma_opens_settings_on_the_main_window, one_sheet_at_a_time,
    the_corner_opens_settings_and_help, the_windows_chords_are_not_heard_under_a_sheet,
};
pub(crate) use plugin_boards::*;
pub(crate) use plugins::*;
pub(crate) use skills::*;

/// The main window over a session with a link to a stand-in agent (so that
/// Settings has the app to reach), and the folder it keeps its files in.
struct Rig {
    handle: WindowHandle<Root>,
    session_view: Entity<SessionView>,
    /// A second session, in front, when the rig has two.
    _other: Option<Entity<SessionView>>,
    shell: Entity<Shell>,
    saver: std::sync::Arc<Saver>,
    /// The workspace's folder (or the one it is made in), kept while the rig
    /// lives.
    kept: Option<tempfile::TempDir>,
}

fn rig(cx: &mut HeadlessAppContext) -> Rig {
    build(cx, false, None)
}

/// [`rig`] in a fresh folder named `lulu-coding-agent`, for a board that
/// shows the workspace's name: the name is the same on every run, and the
/// folder holds nothing another board saved.
fn named_rig(cx: &mut HeadlessAppContext) -> Rig {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("lulu-coding-agent");
    std::fs::create_dir(&dir).unwrap();
    build(cx, false, Some((dir, parent)))
}

fn build(
    cx: &mut HeadlessAppContext,
    two: bool,
    fixed: Option<(std::path::PathBuf, tempfile::TempDir)>,
) -> Rig {
    let (dir, temp) = fixed.unwrap_or_else(|| {
        let temp = tempfile::tempdir().unwrap();
        (temp.path().to_path_buf(), temp)
    });
    let storage = agent::StorageDirs::at(&dir);
    let memory = capability_memory::MemoryCapability::in_storage(&storage).session_memory();
    let (backend, saver) = backend(&board_config(), &dir);
    let (op_tx, _ops) = tokio::sync::mpsc::channel(8);
    let link = Link {
        bridge: backend.bridge,
        op_tx,
        memory,
        saver: saver.clone(),
    };
    let second_link = link.clone();
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        lulu_app::views::on_app_action(cx);
        cx.set_global(lulu_app::catalog::Catalog::default());
    });
    let mut made = None;
    let handle = cx
        .open_window(size(px(1280.), px(820.)), |window, cx| {
            let session_view = cx.new(|cx| {
                SessionView::new(
                    Some(link),
                    None,
                    Facts::new(board_config(), None),
                    dir.clone(),
                    window,
                    cx,
                )
            });
            let shell = Shell::over(session_view.clone(), window, cx);
            let other = two.then(|| {
                let other = cx.new(|cx| {
                    SessionView::new(
                        Some(second_link),
                        None,
                        Facts::new(board_config(), None),
                        dir.clone(),
                        window,
                        cx,
                    )
                });
                shell.update(cx, |shell, cx| {
                    shell.adopt(other.clone(), dir.clone(), window, cx);
                    shell.switch_to(1, window, cx);
                });
                other
            });
            made = Some((session_view, other, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (session_view, other, shell) = made.unwrap();
    let rig = Rig {
        handle,
        session_view,
        _other: other,
        shell,
        saver,
        kept: Some(temp),
    };
    rig.frame(cx);
    rig
}

impl Rig {
    fn frame(&self, cx: &mut HeadlessAppContext) {
        cx.update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.settle();
    }

    fn press(&self, cx: &mut HeadlessAppContext, key: &str) {
        cx.update_window(self.handle.into(), |_, window, cx| window.press(key, cx))
            .unwrap();
        self.frame(cx);
    }

    fn settings_up(&self, cx: &mut HeadlessAppContext) -> bool {
        cx.update(|cx| settings::current(cx).is_some())
    }

    fn help_up(&self, cx: &mut HeadlessAppContext) -> bool {
        cx.update(|cx| help_sheet::current(cx).is_some())
    }

    fn up(&self, cx: &mut HeadlessAppContext) -> bool {
        cx.update(|cx| self.shell.read(cx).sheet_open())
    }

    fn windows(cx: &mut HeadlessAppContext) -> usize {
        cx.update(|cx| cx.windows().len())
    }

    fn has(&self, cx: &mut HeadlessAppContext, id: &'static str) -> bool {
        cx.update_window(self.handle.into(), |_, window, _| {
            window.try_find(id).is_some()
        })
        .unwrap()
    }
}

/// A project plugin `name` in `folder` with a skill and `hooks` as its
/// `dev.lulu/hooks.json`.
fn project_plugin(folder: &Path, name: &str, description: &str, hooks: &str) -> std::path::PathBuf {
    let dir = folder.join(".lulu/plugins").join(name);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::create_dir_all(dir.join("skills/notes")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"{name}","description":"{description}"}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("skills/notes/SKILL.md"),
        "---\nname: notes\ndescription: Notes\n---\nBody\n",
    )
    .unwrap();
    std::fs::write(dir.join("dev.lulu/hooks.json"), hooks).unwrap();
    dir
}

/// The three plugins of the board and the flows, in the rig's workspace:
/// `redact-paths` (it will be trusted and on, its gate checked), `shell-guard`
/// (asks before it loads) and `turn-log` (trusted, then off).
fn three_plugins(folder: &Path) -> [std::path::PathBuf; 3] {
    let plugins = [
        project_plugin(
            folder,
            "redact-paths",
            "Keeps absolute paths out of answers",
            r#"{"protocol":1,"hooks":{
                "before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash|write","timeout_ms":500},
                "after_finish":{"command":["./dev.lulu/redact"],"status_message":"Redacting paths"}}}"#,
        ),
        project_plugin(
            folder,
            "shell-guard",
            "Refuses shell commands that reach outside the project",
            r#"{"protocol":1,"hooks":{"before_tool":{"command":["./dev.lulu/gate"],"matcher":"bash"}}}"#,
        ),
        project_plugin(
            folder,
            "turn-log",
            "Writes a line to a log after each turn",
            r#"{"protocol":1,"hooks":{"after_turn":{"command":["./dev.lulu/log"],"async":true}}}"#,
        ),
    ];
    // `redact-paths` bundles one server, listed as a read-only line.
    std::fs::write(
        plugins[0].join("mcp.json"),
        r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{
            "browser":{"type":"stdio","command":"npx","args":["-y","browser-mcp@1.2.0","--user-data-dir=${PLUGIN_DATA}/profile"]}}}"#,
    )
    .unwrap();
    record_check(&plugins[0]);
    plugins
}

/// A hermetic Lulu home with no global plugin and no check record: the one
/// the boards share.
pub(crate) fn plugins_home() -> std::path::PathBuf {
    let home = super::live::process_home().to_path_buf();
    std::fs::remove_dir_all(home.join("plugins")).ok();
    std::fs::remove_dir_all(home.join("plugin-checks")).ok();
    home
}

/// The registry's index the Plugins tests and boards read, instead of the
/// network: two plugins to install and `redact-paths`, which the boards have
/// installed and the page then leaves out.
fn registry_index() -> lulu_sdk::capabilities::plugins::registry::Index {
    lulu_sdk::capabilities::plugins::registry::Index::parse(
        r#"{"version":1,"plugins":{
            "lulu-chrome":{"description":"Drive Chrome through DevTools: pages, screenshots, network and console","versions":["0.1.0","0.2.0"],"hooks":[],"language":"typescript"},
            "lulu-playwright":{"description":"Browse and test the web with Playwright, through lulu's egress proxy","versions":["0.1.0"],"language":"typescript"},
            "redact-paths":{"description":"Keeps absolute paths out of answers","versions":["0.3.1"],"language":"rust"}}}"#,
    )
    .unwrap()
}

/// What the page reads as the registry from here on: `answer`, at once.
fn registry_says(
    cx: &mut HeadlessAppContext,
    answer: Result<lulu_sdk::capabilities::plugins::registry::Index, String>,
) {
    cx.update(|cx| {
        cx.set_global(settings::plugins::RegistryFeed::fixed(
            answer.map_err(Into::into),
        ));
    });
}

/// A global plugin `name`, written straight into the Lulu home.
pub(crate) fn global_plugin(name: &str, description: &str) {
    let dir = super::live::process_home().join("plugins").join(name);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{"$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json","name":"{name}","description":"{description}"}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        r#"{"protocol":1,"hooks":{}}"#,
    )
    .unwrap();
}

/// lulu's record of a check of the plugin in `dir` (`redact-paths`): its
/// gate passed and its `after_finish` failed.
fn record_check(dir: &Path) {
    use lulu_sdk::capabilities::plugins::check::{CheckRecord, HookCheck};
    let home = super::live::process_home().to_path_buf();
    let mut hooks = std::collections::BTreeMap::new();
    hooks.insert("before_tool".to_owned(), HookCheck::Passed { millis: 4 });
    hooks.insert(
        "after_finish".to_owned(),
        HookCheck::Failed {
            step: "Protocol(IdMismatch)".to_owned(),
            message: "the answer's id was 2".to_owned(),
        },
    );
    CheckRecord {
        plugin: lulu_sdk::capabilities::plugins::switch_key(dir),
        checked_at: 0,
        hooks,
        content_hash: lulu_sdk::capabilities::plugins::content_hash(dir).unwrap(),
    }
    .write(&home.join("plugin-checks"))
    .unwrap();
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    mcp_reads_a_plugins_servers_by_the_name_the_model_is_shown(context());
    the_corner_opens_settings_and_help(context());
    skills_are_managed_in_settings(context());
    plugins_are_managed_in_settings(context());
    a_crowded_plugins_page_keeps_its_lines_apart(context());
    an_empty_plugins_page_points_at_the_registry(context());
    plugins_are_added_from_the_page(context());
    cmd_comma_opens_settings_on_the_main_window(context());
    a_sheet_closes_four_ways(context());
    one_sheet_at_a_time(context());
    the_windows_chords_are_not_heard_under_a_sheet(context());
    a_sheet_closes_the_overlays_of_the_session_first(context());
    a_sheet_closes_the_windows_transients_first(context());
    a_rename_in_hand_does_not_take_the_keyboard_from_a_sheet(context());
    a_field_in_hand_is_saved_when_the_sheet_closes(context());
    a_narrow_window_is_filled_by_the_sheet(context());
}
