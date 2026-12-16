//! The composer's `+` and its Add menu (`app.md` §9.1, §9.12, §11),
//! headless: the board of the menu open with its Plugins submenu, then each
//! row's action, the Skills and Plugins submenus by the keys and the
//! pointer, a switch flipped off and on, the ways the menu closes, and the
//! bugs a person found in the first build (one highlight, where the menu
//! stands, the way to a submenu, an off switch on a lit row). The choosers
//! are a test's (`platform::Choosers`): the test answers them itself.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::Path;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, AnyWindowHandle, Entity, HeadlessAppContext, Pixels, Point, SharedString,
};
use lulu_app::facts::Facts;
use lulu_app::platform::{Choose, Choosers};
use lulu_app::views::{SessionView, Submenu};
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

/// The skills the Lulu home holds: two global ones.
const SKILLS: [(&str, &str); 2] = [
    (
        "release-notes",
        "Writes the release notes from the merged changes",
    ),
    ("review-diff", "Reviews the staged diff before a commit"),
];

/// The workspace the windows here are on.
const WORKSPACE: &str = "/Users/you/lulu-coding-agent";

/// A global skill `name`, written straight into the Lulu home.
fn global_skill(name: &str, description: &str) {
    let dir = super::live::process_home().join("skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\nBody\n"),
    )
    .unwrap();
}

/// A window on the board's config with the two global plugins and skills in
/// the scratch Lulu home and the choosers kept by the test.
fn setup(
    cx: &mut HeadlessAppContext,
    dark: bool,
) -> (AnyWindowHandle, Entity<SessionView>, Choosers) {
    super::sheets::plugins_home();
    for (name, description) in PLUGINS {
        super::sheets::global_plugin(name, description);
    }
    for (name, description) in SKILLS {
        global_skill(name, description);
    }
    let choosers = Choosers::default();
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        cx.set_global(choosers.clone());
    });
    let config = board_config();
    let model = config.model.clone();
    let (handle, session_view) = window(cx, Facts::new(config, model), dark);
    frame(cx, handle);
    (handle, session_view, choosers)
}

/// Take the plugins and skills out of the Lulu home again: the boards after
/// these read it too.
fn teardown() {
    super::sheets::plugins_home();
    for (name, _) in SKILLS {
        std::fs::remove_dir_all(super::live::process_home().join("skills").join(name)).ok();
    }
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

/// Move the pointer to `to`, as a person's hand does: an event per step.
fn move_to(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, to: Point<Pixels>) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: to,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
}

/// Where `id` is drawn.
fn bounds(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    id: &str,
) -> gpui_kit::Bounds<Pixels> {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds()
    })
    .unwrap()
}

fn drawn(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) -> bool {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

/// The submenu that is up, and whether it has the keyboard.
fn submenu(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
) -> Option<(Submenu, bool)> {
    cx.update_window(handle, |_, window, cx| {
        session_view.read(cx).add_submenu(window)
    })
    .unwrap()
}

/// The rows of the menu and of its submenu that show the focus.
fn lit(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
) -> (Option<String>, Option<String>) {
    cx.update(|cx| session_view.read(cx).add_menu_focus())
}

fn open(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> bool {
    cx.update(|cx| session_view.read(cx).add_menu_open())
}

/// A plugin row's id: its folder, as the plugins capability finds it.
fn plugin_id(name: &str) -> String {
    let entries = lulu_sdk::capabilities::plugins::sheet::entries(
        &board_config(),
        &[std::path::PathBuf::from(WORKSPACE)],
    );
    let entry = entries
        .iter()
        .find(|entry| entry.name == name)
        .expect("the plugin is found");
    format!("plugin:{}", entry.dir.display())
}

/// A plugin's row element in the submenu.
fn plugin_row(name: &str) -> String {
    format!("plugins-row-{}", plugin_id(name))
}

/// A skill's row element in the submenu: its id is its root and its name.
fn skill_row(name: &str) -> String {
    let config = board_config();
    let folders = [std::path::PathBuf::from(WORKSPACE)];
    let roots = lulu_sdk::capabilities::plugins::session_skill_roots(&config, &folders);
    let entries = capability_skills::sheet::entries(&config, config.profile(), &folders, &roots);
    let entry = entries
        .iter()
        .find(|entry| entry.skill.name == name)
        .expect("the skill is found");
    format!("skills-row-skill:{}", entry.id())
}

/// The Add menu board: the `+` pressed, the menu over the composer with its
/// five rows and `⌘U`, Plugins opened beside it with its two switches,
/// `turn-log` switched off, and `Manage plugins…` under a rule.
pub(crate) fn board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    let (handle, session_view, _choosers) = setup(&mut cx, dark);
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
        "popover-row-add-skills",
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
    drop(session_view);
    teardown();
}

/// Each row's action, `⌘U`, the submenu by the keys and by the pointer, a
/// plugin switched off and on in the window's config, and the ways the menu
/// closes, the keyboard back in the text each time.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn rows_keys_and_closing(mut cx: HeadlessAppContext) {
    let (handle, session_view, choosers) = setup(&mut cx, true);
    let folder = tempfile::tempdir().unwrap();
    let notes = folder.path().join("notes.md");
    std::fs::write(&notes, "# notes\n").unwrap();
    let shot = folder.path().join("shot.png");
    std::fs::write(&shot, png(4, 4, |_, _| [200, 80, 40])).unwrap();
    let docs = folder.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    let answer = |cx: &mut HeadlessAppContext, paths: Vec<std::path::PathBuf>| {
        cx.update_window(handle, |_, window, cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.chosen_attachments(paths, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
    };
    let asked = || choosers.0.borrow_mut().drain(..).collect::<Vec<_>>();
    let draft = |cx: &mut HeadlessAppContext| cx.update(|cx| session_view.read(cx).draft(cx));
    let typing = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle, |_, window, cx| {
            session_view.read(cx).composer_editor_focused(window, cx)
        })
        .unwrap()
    };

    // Open, then esc; a second press on the `+` closes it too. The keyboard
    // goes back to the text each time.
    click(&mut cx, handle, "composer-add");
    assert!(open(&mut cx, &session_view));
    assert!(!typing(&mut cx), "the menu has the keyboard");
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx, &session_view), "esc closes it");
    assert!(typing(&mut cx), "and the text has the keyboard");
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "composer-add");
    assert!(!open(&mut cx, &session_view), "a second press closes it");
    assert!(typing(&mut cx));
    click(&mut cx, handle, "composer-add");
    assert!(open(&mut cx, &session_view), "and a third opens it again");
    press(&mut cx, handle, "escape");

    // Add files or photos: the chooser for files; what it answers is
    // attached as a drop is, an image as its chip.
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "popover-row-add-files");
    assert!(!open(&mut cx, &session_view), "choosing closes it");
    assert_eq!(asked(), [Choose::Files]);
    assert_eq!(
        cx.update(|cx| session_view.read(cx).choosing()),
        Some(Choose::Files)
    );
    answer(&mut cx, vec![notes.clone(), shot]);
    let text = draft(&mut cx);
    assert!(text.contains(&format!("@{}", notes.display())), "{text}");
    assert!(text.contains("[Image #1]"), "{text}");
    assert_eq!(cx.update(|cx| session_view.read(cx).choosing()), None);
    assert!(drawn(&mut cx, handle, "attached-1"), "the image's card");
    assert!(typing(&mut cx));

    // `⌘U` asks the same, with the menu open too; a cancelled chooser adds
    // nothing.
    press(&mut cx, handle, "cmd-u");
    assert_eq!(asked(), [Choose::Files]);
    answer(&mut cx, Vec::new());
    assert_eq!(draft(&mut cx), text);
    click(&mut cx, handle, "composer-add");
    press(&mut cx, handle, "cmd-u");
    assert_eq!(asked(), [Choose::Files], "⌘U over the menu");
    assert!(!open(&mut cx, &session_view), "closes it");
    answer(&mut cx, Vec::new());
    assert!(typing(&mut cx));

    // Add folder: the chooser for folders, each a mention ending in `/`.
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "popover-row-add-folder");
    assert_eq!(asked(), [Choose::Folders]);
    answer(&mut cx, vec![docs.clone()]);
    let text = draft(&mut cx);
    assert!(text.contains(&format!("@{}/", docs.display())), "{text}");

    // Slash commands: the menu gone, no palette, a slash before what is
    // written and the `/` list up over the composer, the one `/` typed shows.
    let written = draft(&mut cx);
    click(&mut cx, handle, "composer-add");
    click(&mut cx, handle, "popover-row-add-commands");
    assert!(!open(&mut cx, &session_view));
    cx.update(|cx| {
        assert!(session_view.read(cx).palette().is_none(), "no palette");
        assert!(session_view.read(cx).slash_open(), "the / list");
        assert_eq!(
            session_view.read(cx).draft(cx),
            format!("/ {}", written.trim_start())
        );
    });
    // What is typed narrows it; `enter` puts the command in place of the
    // word, before what was written, and runs nothing.
    cx.update_window(handle, |_, window, cx| window.input("as", cx))
        .unwrap();
    frame(&mut cx, handle);
    press(&mut cx, handle, "enter");
    cx.update(|cx| {
        assert!(!session_view.read(cx).slash_open());
        assert_eq!(
            session_view.read(cx).draft(cx),
            format!("/aside {}", written.trim_start())
        );
    });
    cx.update_window(handle, |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text("", window, cx);
        });
    })
    .unwrap();

    // The keys: `↓` to Plugins, `→` opens the submenu with the keyboard and
    // its first row lit, `←` gives it back, `enter` opens it again, `esc`
    // closes it alone and a second `esc` the menu.
    click(&mut cx, handle, "composer-add");
    for _ in 0..5 {
        press(&mut cx, handle, "down");
    }
    assert_eq!(
        lit(&mut cx, &session_view).0.as_deref(),
        Some("add-plugins")
    );
    assert_eq!(submenu(&mut cx, handle, &session_view), None);
    press(&mut cx, handle, "right");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        Some((Submenu::Plugins, true)),
        "→ opens it"
    );
    assert_eq!(
        lit(&mut cx, &session_view).1,
        Some(plugin_id("session-notes")),
        "its first row is lit"
    );
    press(&mut cx, handle, "left");
    assert_eq!(submenu(&mut cx, handle, &session_view), None, "← closes it");
    assert!(open(&mut cx, &session_view), "the menu stays");
    press(&mut cx, handle, "enter");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        Some((Submenu::Plugins, true)),
        "enter opens it"
    );
    press(&mut cx, handle, "escape");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        None,
        "esc closes it first"
    );
    assert!(open(&mut cx, &session_view));
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx, &session_view), "then the menu");
    assert!(typing(&mut cx));

    // The pointer: on Plugins the submenu opens, the menu keeping the keys;
    // on another row it goes.
    click(&mut cx, handle, "composer-add");
    hover(&mut cx, handle, "popover-row-add-plugins");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        Some((Submenu::Plugins, false)),
        "the pointer opens it"
    );
    hover(&mut cx, handle, "popover-row-add-files");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        None,
        "another row closes it"
    );

    // A switch flips its plugin in the config and the submenu stays; again,
    // and it is back on.
    hover(&mut cx, handle, "popover-row-add-plugins");
    let off = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| session_view.read(cx).facts.config().plugins_off().len())
    };
    assert_eq!(off(&mut cx), 0);
    click(&mut cx, handle, &plugin_row("session-notes"));
    assert_eq!(off(&mut cx), 1, "switched off");
    assert!(
        submenu(&mut cx, handle, &session_view).is_some(),
        "the submenu stays"
    );
    click(&mut cx, handle, &plugin_row("session-notes"));
    assert_eq!(off(&mut cx), 0, "and on");

    // A press outside closes both.
    // (On the rule between the provider and the model: the middle of the tray
    // is a fact now that the composer is 760 px wide.)
    click(&mut cx, handle, "fact-divider");
    assert!(!open(&mut cx, &session_view), "a press outside closes it");
    assert_eq!(submenu(&mut cx, handle, &session_view), None);
    assert!(typing(&mut cx));
    teardown();
}

/// Skills: a submenu like Plugins', a switch for each skill the session
/// finds, written to the window's config, by the pointer and by the keys.
fn skills_switch_like_plugins(mut cx: HeadlessAppContext) {
    use capability_skills::SkillsConfigExt as _;
    let (handle, session_view, _choosers) = setup(&mut cx, true);
    let off = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| session_view.read(cx).facts.config().skills_off().len())
    };
    click(&mut cx, handle, "composer-add");
    hover(&mut cx, handle, "popover-row-add-skills");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        Some((Submenu::Skills, false))
    );
    for (name, _) in SKILLS {
        assert!(drawn(&mut cx, handle, &skill_row(name)), "{name} is listed");
    }
    assert!(drawn(&mut cx, handle, "skills-row-manage-skills"));
    assert_eq!(off(&mut cx), 0);
    click(&mut cx, handle, &skill_row("review-diff"));
    assert_eq!(off(&mut cx), 1, "switched off");
    // Plugins in its place, by the pointer. Bug: the press on the switch had
    // given the Skills submenu the keyboard, and replacing it dropped the
    // keyboard on the floor, so `esc` did nothing; now the menu has it.
    hover(&mut cx, handle, "popover-row-add-plugins");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        Some((Submenu::Plugins, false))
    );
    press(&mut cx, handle, "escape");
    assert!(!open(&mut cx, &session_view), "esc reaches the menu");

    // By the keys: `↓` four times to Skills, `→`, `enter` on its first row.
    click(&mut cx, handle, "composer-add");
    for _ in 0..4 {
        press(&mut cx, handle, "down");
    }
    press(&mut cx, handle, "right");
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        Some((Submenu::Skills, true))
    );
    press(&mut cx, handle, "enter");
    assert_eq!(off(&mut cx), 2, "the first skill switched off too");
    press(&mut cx, handle, "escape");
    press(&mut cx, handle, "escape");
    teardown();
}

/// Bug: the menu opened by a press lit its first row, and the pointer lit
/// another beside it, two rows lit at once (three with the submenu's first);
/// and the first `↓` skipped the first row. Now no row is lit until the
/// pointer or a key picks one, the pointer moves the one highlight, and `↓`
/// lands on the first row.
fn one_highlight_follows_the_pointer_and_the_keys(mut cx: HeadlessAppContext) {
    let (handle, session_view, _choosers) = setup(&mut cx, true);
    click(&mut cx, handle, "composer-add");
    assert_eq!(
        lit(&mut cx, &session_view),
        (None, None),
        "nothing lit on opening"
    );
    hover(&mut cx, handle, "popover-row-add-commands");
    assert_eq!(
        lit(&mut cx, &session_view).0.as_deref(),
        Some("add-commands")
    );
    hover(&mut cx, handle, "popover-row-add-folder");
    assert_eq!(
        lit(&mut cx, &session_view).0.as_deref(),
        Some("add-folder"),
        "the highlight moved with the pointer"
    );
    press(&mut cx, handle, "down");
    assert_eq!(
        lit(&mut cx, &session_view).0.as_deref(),
        Some("add-commands"),
        "the keys go on from the pointer's row"
    );
    hover(&mut cx, handle, "popover-row-add-plugins");
    assert_eq!(
        lit(&mut cx, &session_view),
        (Some("add-plugins".to_string()), None),
        "the submenu the pointer opened lights nothing yet"
    );
    hover(&mut cx, handle, &plugin_row("turn-log"));
    assert_eq!(lit(&mut cx, &session_view).1, Some(plugin_id("turn-log")));
    press(&mut cx, handle, "escape");
    click(&mut cx, handle, "composer-add");
    press(&mut cx, handle, "down");
    assert_eq!(
        lit(&mut cx, &session_view).0.as_deref(),
        Some("add-files"),
        "the first ↓ lands on the first row"
    );
    press(&mut cx, handle, "escape");
    click(&mut cx, handle, "composer-add");
    press(&mut cx, handle, "up");
    assert_eq!(
        lit(&mut cx, &session_view).0.as_deref(),
        Some("add-plugins"),
        "the first ↑ on the last"
    );
    press(&mut cx, handle, "escape");
    teardown();
}

/// Bug: the menu hung 6 px over the `+`, which sits inside the composer's
/// box, so its bottom covered the box's top edge, and so did the submenu.
/// Now both stand over the box.
fn the_menu_stands_over_the_composer(mut cx: HeadlessAppContext) {
    let (handle, _ws, _choosers) = setup(&mut cx, true);
    click(&mut cx, handle, "composer-add");
    hover(&mut cx, handle, "popover-row-add-plugins");
    let composer = bounds(&mut cx, handle, "composer");
    for part in ["popover", "plugins-menu"] {
        let drawn = bounds(&mut cx, handle, part);
        assert!(
            drawn.bottom() <= composer.top(),
            "{part} ends at {:?}, over the composer at {:?}",
            drawn.bottom(),
            composer.top()
        );
    }
    teardown();
}

/// Bug: on its way from Plugins to the submenu's first rows the pointer
/// crosses the rows above Plugins, and the first of them closed the
/// submenu. Now a pointer heading for the submenu keeps it, and one that
/// goes up the menu still closes it.
fn the_way_to_a_submenu_keeps_it_open(mut cx: HeadlessAppContext) {
    let (handle, session_view, _choosers) = setup(&mut cx, true);
    click(&mut cx, handle, "composer-add");
    hover(&mut cx, handle, "popover-row-add-plugins");
    let row = bounds(&mut cx, handle, "popover-row-add-plugins");
    let target = bounds(&mut cx, handle, &plugin_row("session-notes"));
    let from = point(row.left() + px(40.), row.center().y);
    let to = target.center();
    for step in 0..=12_u8 {
        let t = f32::from(step) / 12.;
        move_to(
            &mut cx,
            handle,
            point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t),
        );
        assert_eq!(
            submenu(&mut cx, handle, &session_view),
            Some((Submenu::Plugins, false)),
            "Plugins' submenu is open at step {step}, the pointer crossing Skills"
        );
    }
    // Straight up from Plugins to Slash commands: that closes it.
    hover(&mut cx, handle, "popover-row-add-plugins");
    let up = bounds(&mut cx, handle, "popover-row-add-commands");
    move_to(&mut cx, handle, point(from.x, row.top() - px(2.)));
    move_to(&mut cx, handle, point(from.x, up.center().y));
    assert_eq!(
        submenu(&mut cx, handle, &session_view),
        None,
        "going up closes it"
    );
    assert_eq!(
        lit(&mut cx, &session_view).0.as_deref(),
        Some("add-commands")
    );
    teardown();
}

/// Bug: an off switch's track was `line`, the colour of a lit row, so on the
/// row under the pointer it was not there. Now it is `hint`, and the track
/// beside its thumb differs from the row under it, in both themes.
fn an_off_switch_shows_on_a_lit_row(mut cx: HeadlessAppContext, dark: bool) {
    let (handle, _ws, _choosers) = setup(&mut cx, dark);
    click(&mut cx, handle, "composer-add");
    hover(&mut cx, handle, "popover-row-add-plugins");
    let row = plugin_row("turn-log");
    click(&mut cx, handle, &row);
    let lit_row = bounds(&mut cx, handle, &row);
    let image = cx.capture_screenshot(handle).expect("Metal rendering");
    let scale = cx
        .update_window(handle, |_, window, _| {
            image.width() as f32 / window.viewport_size().width.as_f32()
        })
        .unwrap();
    let pixel = |x: Pixels, y: Pixels| {
        *image.get_pixel((x.as_f32() * scale) as u32, (y.as_f32() * scale) as u32)
    };
    // The row's padding is 10 px; the track is 28 px wide and its thumb, at
    // the left while off, 12 px: 6 px in from the track's right end is track.
    let track = pixel(lit_row.right() - px(16.), lit_row.center().y);
    let under = pixel(lit_row.left() + px(4.), lit_row.center().y);
    let apart = track
        .0
        .iter()
        .zip(under.0)
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        apart > 24,
        "the off track {track:?} shows on the lit row {under:?}"
    );
    teardown();
}

pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    rows_keys_and_closing(context());
    skills_switch_like_plugins(context());
    one_highlight_follows_the_pointer_and_the_keys(context());
    the_menu_stands_over_the_composer(context());
    the_way_to_a_submenu_keeps_it_open(context());
    an_off_switch_shows_on_a_lit_row(context(), true);
    an_off_switch_shows_on_a_lit_row(context(), false);
}
