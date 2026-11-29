//! The composer's `+` and its Add menu (`app.md` §9.1, §9.12, §11),
//! headless: the board of the menu open with its Plugins submenu, then each
//! row's action, the submenu by the keys and the pointer, a plugin switched
//! off and on, and the ways the menu closes. The choosers are a test's
//! (`platform::Choosers`): the test answers them itself.

use std::path::Path;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, AnyWindowHandle, Entity, HeadlessAppContext, SharedString};
use lulu_app::facts::Facts;
use lulu_app::platform::{Choose, Choosers};
use lulu_app::views::Workspace;
use lulu_sdk::capabilities::plugins::PluginsConfigExt as _;

use super::composer::{board_config, park_pointer, png, save, window};

/// The plugins the board's Lulu home holds: two global ones.
const PLUGINS: [(&str, &str); 2] = [
    (
        "session-notes",
        "Keeps a running summary of the session in a file",
    ),
    ("turn-log", "Writes a line to a log after each turn"),
];

/// A window on the board's config with the two global plugins in the
/// scratch Lulu home and the choosers kept by the test.
fn setup(
    cx: &mut HeadlessAppContext,
    dark: bool,
) -> (AnyWindowHandle, Entity<Workspace>, Choosers) {
    super::sheets::plugins_home();
    for (name, description) in PLUGINS {
        super::sheets::global_plugin(name, description);
    }
    let choosers = Choosers::default();
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        cx.set_global(choosers.clone());
    });
    let config = board_config();
    let model = config.model.clone();
    let (handle, ws) = window(cx, Facts::new(config, model), dark);
    frame(cx, handle);
    (handle, ws, choosers)
}

/// Take the board's plugins out of the Lulu home again: the boards after
/// this one read it too.
fn teardown() {
    super::sheets::plugins_home();
}

fn frame(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn press(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, key: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.press(key, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn hover(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.hover(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn drawn(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) -> bool {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

/// The submenu is up, and whether it has the keyboard.
fn submenu(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    ws: &Entity<Workspace>,
) -> Option<bool> {
    cx.update_window(handle, |_, window, cx| ws.read(cx).plugins_menu(window))
        .unwrap()
}

fn open(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> bool {
    cx.update(|cx| ws.read(cx).add_menu_open())
}

/// A plugin's row in the submenu: its id is its folder, as the plugins
/// capability finds it.
fn plugin_row(name: &str) -> String {
    let entries = lulu_sdk::capabilities::plugins::sheet::entries(
        &board_config(),
        &[std::path::PathBuf::from("/Users/you/lulu-coding-agent")],
    );
    let entry = entries
        .iter()
        .find(|entry| entry.name == name)
        .expect("the plugin is found");
    format!("plugins-row-plugin:{}", entry.dir.display())
}

/// The Add menu board: the `+` pressed, the menu over it with its four rows
/// and `⌘U`, Plugins opened beside it with its two switches, `turn-log`
/// switched off, and `Manage plugins…` under a rule.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let (handle, ws, _choosers) = setup(&mut cx, dark);
    assert!(
        !drawn(&mut cx, handle, "fact-commands"),
        "the tray has no Commands"
    );
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "popover-row-add-plugins");
    click(&mut cx, handle, &plugin_row("turn-log"));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let menu = window.find("popover").bounds();
        let button = window.find("composer-add").bounds();
        assert!(menu.bottom() <= button.top(), "over the +");
        assert!(
            (menu.left() - button.left()).abs() < px(1.),
            "on its left edge"
        );
        for part in ["popover-title", "popover-foot", "popover-scrim"] {
            assert!(window.try_find(part).is_none(), "a menu has no {part}");
        }
        let sub = window.find("plugins-menu").bounds();
        let row = window.find("popover-row-add-plugins").bounds();
        assert!(sub.left() >= menu.right(), "beside the menu");
        assert!(
            (sub.bottom() - row.bottom() - px(5.)).abs() < px(1.5),
            "on its row"
        );
    })
    .unwrap();
    for id in [
        "popover-row-add-files",
        "popover-row-add-folder",
        "popover-row-add-commands",
        "plugins-row-manage-plugins",
    ] {
        assert!(drawn(&mut cx, handle, id), "{id}");
    }
    assert!(drawn(&mut cx, handle, &plugin_row("session-notes")));
    park_pointer(&mut cx, handle);
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-add-menu", dark),
    );
    drop(ws);
    teardown();
}

/// Each row's action, `⌘U`, the submenu by the keys and by the pointer, a
/// plugin switched off and on in the window's config, and the ways the menu
/// closes.
fn rows_keys_and_closing(mut cx: HeadlessAppContext) {
    let (handle, ws, choosers) = setup(&mut cx, true);
    let folder = tempfile::tempdir().unwrap();
    let notes = folder.path().join("notes.md");
    std::fs::write(&notes, "# notes\n").unwrap();
    let shot = folder.path().join("shot.png");
    std::fs::write(&shot, png(4, 4, |_, _| [200, 80, 40])).unwrap();
    let docs = folder.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    let answer = |cx: &mut HeadlessAppContext, paths: Vec<std::path::PathBuf>| {
        cx.update_window(handle, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.chosen_attachments(paths, window, cx));
            window.render_frame(cx);
        })
        .unwrap();
    };
    let asked = |cx: &mut HeadlessAppContext| {
        let _ = cx;
        choosers.0.borrow_mut().drain(..).collect::<Vec<_>>()
    };
    let draft = |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).draft(cx));

    // Open, then esc; a second press on the `+` closes it too.
    click(&mut cx, handle, "composer-add");
    assert!(open(&mut cx, &ws));
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx, &ws), "esc closes it");
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "composer-add");
    assert!(!open(&mut cx, &ws), "a second press closes it");

    // Add files or photos: the chooser for files; what it answers is
    // attached as a drop is, an image as its chip.
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "popover-row-add-files");
    assert!(!open(&mut cx, &ws), "choosing closes it");
    assert_eq!(asked(&mut cx), [Choose::Files]);
    assert_eq!(cx.update(|cx| ws.read(cx).choosing()), Some(Choose::Files));
    answer(&mut cx, vec![notes.clone(), shot]);
    let text = draft(&mut cx);
    assert!(text.contains(&format!("@{}", notes.display())), "{text}");
    assert!(text.contains("[Image #1]"), "{text}");
    assert_eq!(cx.update(|cx| ws.read(cx).choosing()), None);
    assert!(drawn(&mut cx, handle, "attached-1"), "the image's card");

    // `⌘U` asks the same; a cancelled chooser adds nothing.
    press(&mut cx, handle, "cmd-u");
    assert_eq!(asked(&mut cx), [Choose::Files]);
    answer(&mut cx, Vec::new());
    assert_eq!(draft(&mut cx), text);

    // Add folder: the chooser for folders, each a mention ending in `/`.
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "popover-row-add-folder");
    assert_eq!(asked(&mut cx), [Choose::Folders]);
    answer(&mut cx, vec![docs.clone()]);
    let text = draft(&mut cx);
    assert!(text.contains(&format!("@{}/", docs.display())), "{text}");

    // Slash commands: the palette on the commands, the menu gone.
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "popover-row-add-commands");
    assert!(!open(&mut cx, &ws));
    cx.update(|cx| assert!(ws.read(cx).palette().is_some(), "the palette"));
    press(&mut cx, handle, "escape");
    cx.update(|cx| assert!(ws.read(cx).palette().is_none()));

    // The keys: `↓` to Plugins, `→` opens the submenu with the keyboard,
    // `←` gives it back, `enter` opens it again, `esc` closes it alone and a
    // second `esc` the menu.
    click(&mut cx, handle, "composer-add");
    for _ in 0..3 {
        press(&mut cx, handle, "down");
    }
    assert_eq!(submenu(&mut cx, handle, &ws), None);
    press(&mut cx, handle, "right");
    assert_eq!(submenu(&mut cx, handle, &ws), Some(true), "→ opens it");
    press(&mut cx, handle, "left");
    assert_eq!(submenu(&mut cx, handle, &ws), None, "← closes it");
    assert!(open(&mut cx, &ws), "the menu stays");
    press(&mut cx, handle, "enter");
    assert_eq!(submenu(&mut cx, handle, &ws), Some(true), "enter opens it");
    press(&mut cx, handle, "escape");
    assert_eq!(submenu(&mut cx, handle, &ws), None, "esc closes it first");
    assert!(open(&mut cx, &ws));
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx, &ws), "then the menu");

    // The pointer: on Plugins the submenu opens, the menu keeping the keys;
    // on another row it goes.
    click(&mut cx, handle, "composer-add");
    hover(&mut cx, handle, "popover-row-add-plugins");
    assert_eq!(
        submenu(&mut cx, handle, &ws),
        Some(false),
        "the pointer opens it"
    );
    hover(&mut cx, handle, "popover-row-add-files");
    assert_eq!(submenu(&mut cx, handle, &ws), None, "another row closes it");

    // A switch flips its plugin in the config and the submenu stays; again,
    // and it is back on.
    hover(&mut cx, handle, "popover-row-add-plugins");
    let off = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| ws.read(cx).facts.config().plugins_off().len())
    };
    assert_eq!(off(&mut cx), 0);
    click(&mut cx, handle, &plugin_row("session-notes"));
    assert_eq!(off(&mut cx), 1, "switched off");
    assert!(submenu(&mut cx, handle, &ws).is_some(), "the submenu stays");
    click(&mut cx, handle, &plugin_row("session-notes"));
    assert_eq!(off(&mut cx), 0, "and on");

    // A press outside closes both.
    click(&mut cx, handle, "tray");
    assert!(!open(&mut cx, &ws), "a press outside closes it");
    assert_eq!(submenu(&mut cx, handle, &ws), None);
    teardown();
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    rows_keys_and_closing(context());
}
