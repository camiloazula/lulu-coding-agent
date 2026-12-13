//! The Palette and Help sheet boards (`app.md` §11), headless: `⌘K` over
//! `mo`, the keys that reach the palette and Help, and the Help sheet's
//! four sections. Each render goes to `target/screenshots/` for review.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::Path;

use agent::capabilities_core::SessionMeta;
use agent::{AgentEvent, ToolLabel};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::catalog::{Catalog, SkillRow, ToolRow};
use lulu_app::facts::Facts;
use lulu_app::help::Section;
use lulu_app::palette::Group;
use lulu_app::sessions::SessionRow;
use lulu_app::views::help as help_sheet;
use lulu_app::views::{SessionView, Which};

/// What the started agent would give: a skill and a few tools.
fn catalog() -> Catalog {
    Catalog {
        skills: vec![SkillRow {
            name: "release-model".to_string(),
            description: "Take a project to a public release · project skill, trusted".to_string(),
            aliases: Vec::new(),
            usage: None,
        }],
        tools: vec![
            ToolRow {
                name: "read".to_string(),
                label: "Read".to_string(),
                description: "Read a file, or a range of lines of one, from the workspace."
                    .to_string(),
            },
            ToolRow {
                name: "edit".to_string(),
                label: "Edit".to_string(),
                description: "Replace text in a file; the change is shown as a diff.".to_string(),
            },
            ToolRow {
                name: "run".to_string(),
                label: "Run".to_string(),
                description: "Run a shell command in the workspace and return its output."
                    .to_string(),
            },
        ],
    }
}

/// Sessions of two workspaces, as the memory capability would list them.
/// The times are written as before the epoch, and the window's clock is held
/// still at [`lulu_app::clock::STILL_NOW`]: each is moved by as much, so the
/// words (`1h ago`) are what they were written to be.
fn sessions() -> Vec<SessionMeta> {
    let held = lulu_app::clock::Clock::Still.now_utc();
    let session = |id: &str, cwd: &str, when: &str, turns: usize, title: &str| SessionMeta {
        id: id.to_string(),
        timestamp: (chrono::DateTime::parse_from_rfc3339(when).unwrap().to_utc()
            + held.signed_duration_since(chrono::DateTime::UNIX_EPOCH))
        .to_rfc3339(),
        model: String::new(),
        cwd: cwd.to_string(),
        turns,
        title: Some(title.to_string()),
        archived: false,
        pinned: None,
    };
    vec![
        session(
            "s-1",
            "/Users/you/lulu-coding-agent",
            "1969-12-30T23:00:00Z",
            14,
            "Chips take syn_* colours",
        ),
        session(
            "s-2",
            "/Users/you/coco-mcp-inspector",
            "1969-12-31T23:00:00Z",
            8,
            "Refactor the bridge",
        ),
        session(
            "s-3",
            "/Users/you/lulu-coding-agent",
            "1969-12-28T23:00:00Z",
            3,
            "Long paste as a chip",
        ),
    ]
}

/// The window the Palette board draws over: a finished turn and the tray.
pub(crate) fn workspace(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    let model: agent::ModelRef = "openai:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    let mut entity = None;
    let handle = cx
        .open_window(
            size(px(lulu_app::WINDOW_SIZE.0), px(lulu_app::WINDOW_SIZE.1)),
            |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut ws = SessionView::new(
                        None,
                        None,
                        facts,
                        "/Users/you/lulu-coding-agent".into(),
                        window,
                        cx,
                    );
                    ws.hold_clock_still();
                    ws.set_sessions(
                        vec![
                            SessionRow {
                                tree: None,
                                id: "s-0".to_string(),
                                title: "Shell card says esc skip".to_string(),
                                when: "now".to_string(),
                                age: lulu_app::sessions::Age::Today,
                                at: chrono::DateTime::UNIX_EPOCH + chrono::Duration::days(1),
                                pinned: None,
                            },
                            SessionRow {
                                tree: None,
                                id: "s-1".to_string(),
                                title: "Chips take syn_* colours".to_string(),
                                when: "yesterday".to_string(),
                                age: lulu_app::sessions::Age::Yesterday,
                                at: chrono::DateTime::UNIX_EPOCH,
                                pinned: None,
                            },
                        ],
                        Some("s-0".to_string()),
                    );
                    ws.begin_turn("the shell card should say esc skip, not esc leave out", cx);
                    ws.apply_events(
                        vec![
                            AgentEvent::ToolStart {
                                name: "edit".to_string(),
                                label: ToolLabel {
                                    verb: "Edit".to_string(),
                                    target: agent::model::LabelTarget::Path(
                                        "clients/cli/src/tui/shell.rs".to_string(),
                                    ),
                                },
                                args: serde_json::json!({}),
                                call_id: "c-1".to_string(),
                            },
                            AgentEvent::ToolEnd {
                                call_id: "c-1".to_string(),
                                result: "{\"ok\":true}".to_string(),
                                held: None,
                            },
                            AgentEvent::TextDelta {
                                data: "The card's keys row now reads `enter save · esc skip`."
                                    .to_string(),
                            },
                            AgentEvent::Done {
                                input_tokens: 6_100,
                                output_tokens: 412,
                            },
                            AgentEvent::TurnIdle,
                        ],
                        cx,
                    );
                    ws.set_all_sessions(sessions(), cx);
                    ws
                });
                entity = Some(workspace.clone());
                let shell = lulu_app::views::Shell::over(workspace, window, cx);
                cx.new(|cx| Root::new(shell, window, cx))
            },
        )
        .unwrap();
    (handle, entity.unwrap())
}

fn frame(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn save(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, out: &Path, name: &str) {
    frame(cx, handle);
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    super::golden::record(&image, out, name);
}

fn press(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
}

fn type_text(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, text: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
}

/// The labels of the rows the open palette lists, group by group.
fn listed(cx: &mut HeadlessAppContext, ws: &Entity<SessionView>) -> Vec<(Group, String)> {
    cx.update(|cx| {
        let palette = ws.read(cx).palette().expect("the palette is open").clone();
        palette
            .read(cx)
            .rows()
            .iter()
            .map(|row| (row.group, row.label.clone()))
            .collect()
    })
}

fn labels(rows: &[(Group, String)], group: Group) -> Vec<&str> {
    rows.iter()
        .filter(|(g, _)| *g == group)
        .map(|(_, label)| label.as_str())
        .collect()
}

fn composer(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    text: &str,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.set_composer_text(text, window, cx));
    })
    .unwrap();
}

fn windows(cx: &mut HeadlessAppContext) -> usize {
    cx.update(|cx| cx.windows().len())
}

/// The Palette board: `⌘K` over `mo`.
pub(crate) fn palette(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        cx.set_global(catalog());
        if !dark {
            lulu_app::theme::set_dark(false, None, cx);
        }
    });
    let (handle, ws) = workspace(&mut cx);
    frame(&mut cx, handle);
    assert!(cx.update(|cx| ws.read(cx).palette().is_none()));

    // `⌘K` opens it over a scrim; the filter has the keyboard.
    press(&mut cx, handle, "cmd-k");
    let top = cx
        .update_window(handle.into(), |_, window, _| {
            assert!(window.try_find("palette-overlay").is_some(), "the overlay");
            assert!(window.try_find("palette-scrim").is_some(), "the scrim");
            let panel = window.find("palette-panel").bounds();
            assert_eq!(panel.size.width, px(lulu_app::views::palette::WIDTH));
            // Centred in the window both ways, over the strip and the sidebar,
            // at its tallest: the list of every command fills it.
            assert_eq!(panel.size.height, px(lulu_app::views::palette::tallest(lulu_app::theme::TextSize::DEFAULT)));
            assert!(
                ((panel.top() + panel.bottom()).as_f32() / 2.
                    - window.viewport_size().height.as_f32() / 2.)
                    .abs()
                    <= 1.,
                "centred down the window"
            );
            assert!(
                ((panel.left() + panel.right()).as_f32() / 2.
                    - window.viewport_size().width.as_f32() / 2.)
                    .abs()
                    <= 1.,
                "centred across the window"
            );
            // The filter is the first thing in it, one 15 px line plus padding.
            let filter = window.find("palette-filter").bounds();
            assert!(filter.top() <= panel.top() + px(2.), "the filter is first");
            assert!(
                filter.size.height >= px(lulu_app::theme::Slot::Filter.size_at(lulu_app::theme::TextSize::DEFAULT)),
                "it holds a line of 15 px text"
            );
            panel.top()
        })
        .unwrap();
    // Empty, it lists every group: the commands, the settings, the skills,
    // and the five newest sessions at most.
    let everything = listed(&mut cx, &ws);
    for group in Group::ALL {
        assert!(!labels(&everything, group).is_empty(), "{group:?}");
    }

    type_text(&mut cx, handle, "mo");
    // The memory capability's search found `mo` in the second session's
    // transcript.
    cx.update(|cx| {
        let palette = ws.read(cx).palette().unwrap().clone();
        palette.update(cx, |palette, cx| {
            palette.set_quotes(
                "mo",
                [(
                    "s-2".to_string(),
                    "…we should move the runtime to its own thread, so the window never…"
                        .to_string(),
                )]
                .into(),
                cx,
            );
        });
    });
    let rows = listed(&mut cx, &ws);
    let commands = labels(&rows, Group::Commands);
    assert_eq!(&commands[..2], ["/mode", "/model"], "{commands:?}");
    assert_eq!(
        labels(&rows, Group::Settings),
        ["Defaults › Model", "Permissions › Mode"]
    );
    assert_eq!(labels(&rows, Group::Skills), ["/release-model"]);
    assert_eq!(
        labels(&rows, Group::Sessions),
        ["Refactor the bridge"],
        "the session whose text holds `mo`"
    );
    // The focus is on the first row.
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.update(|cx| {
        let palette = ws.read(cx).palette().unwrap().clone();
        let focused = palette
            .read(cx)
            .focused_row(cx)
            .map(|row| row.label.clone());
        assert_eq!(focused.as_deref(), Some("/mode"));
    });
    // The list is shorter now, and the filter has not moved.
    cx.update_window(handle.into(), |_, window, _| {
        let panel = window.find("palette-panel").bounds();
        assert!(
            panel.size.height
                < px(lulu_app::views::palette::tallest(
                    lulu_app::theme::TextSize::DEFAULT
                )),
            "shorter: {:?}",
            panel.size.height
        );
        assert_eq!(panel.top(), top, "the filter did not move");
    })
    .unwrap();
    save(
        &mut cx,
        handle,
        out,
        if dark {
            "app-palette-dark"
        } else {
            "app-palette-light"
        },
    );

    // `tab` completes the focused command into the composer and closes.
    press(&mut cx, handle, "tab");
    cx.update(|cx| {
        assert!(ws.read(cx).palette().is_none(), "tab closed the palette");
        assert_eq!(ws.read(cx).composer_text(cx), "/mode ");
    });
}

/// `/` at the start of an empty composer, `?` there, `esc`, `⌘B`, `⌘W`.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn keys(mut cx: HeadlessAppContext) {
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        lulu_app::views::on_app_action(cx);
        cx.set_global(catalog());
    });
    let (handle, ws) = workspace(&mut cx);
    frame(&mut cx, handle);

    // `/` is typed, and the `/` list shows over the composer: the commands
    // and the skills, the text keeping the keyboard. No palette.
    type_text(&mut cx, handle, "/");
    frame(&mut cx, handle);
    cx.update(|cx| {
        assert!(ws.read(cx).palette().is_none(), "no palette");
        assert_eq!(ws.read(cx).composer_text(cx), "/");
    });
    let slash = |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).slash_rows());
    let (all, _) = slash(&mut cx).expect("the list is up");
    assert!(
        all.iter().any(|label| label == "/release-model"),
        "skills too"
    );
    cx.update_window(handle.into(), |_, window, _| {
        let list = window.find("slash-menu").bounds();
        let composer = window.find("composer").bounds();
        assert!(
            list.bottom() <= composer.top(),
            "over the composer's top edge"
        );
    })
    .unwrap();

    // What follows the slash narrows it; `esc` hides it and keeps the text.
    type_text(&mut cx, handle, "mo");
    let (rows, focus) = slash(&mut cx).expect("the list is up");
    assert_eq!(&rows[..2], ["/mode", "/model"], "{rows:?}");
    assert_eq!(focus, 0);
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    cx.update(|cx| {
        assert!(ws.read(cx).slash_rows().is_none(), "esc hid it");
        assert_eq!(ws.read(cx).composer_text(cx), "/mo");
    });

    // The next edit shows it again; `↓` moves; `enter` puts the focused
    // command in the text with a space and runs nothing.
    let turns = cx.update(|cx| ws.read(cx).conversation.turns().len());
    type_text(&mut cx, handle, "d");
    press(&mut cx, handle, "down");
    assert_eq!(slash(&mut cx).expect("shown again").1, 1, "on /model");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    cx.update(|cx| {
        assert_eq!(ws.read(cx).composer_text(cx), "/model ");
        assert!(ws.read(cx).slash_rows().is_none(), "the word is finished");
        assert_eq!(ws.read(cx).open_popover_kind(), None, "nothing ran");
        assert_eq!(ws.read(cx).conversation.turns().len(), turns);
    });

    // `enter` again sends the line, a command and not a message: `/model`
    // opens the tray's popover, the one a press on the model fact opens.
    type_text(&mut cx, handle, "openai:x");
    press(&mut cx, handle, "enter");
    frame(&mut cx, handle);
    cx.update(|cx| {
        assert_eq!(ws.read(cx).open_popover_kind(), Some(Which::Model));
        assert_eq!(ws.read(cx).conversation.turns().len(), turns);
    });
    // `⌘W` closes the popover before it would close the window.
    let before_close = windows(&mut cx);
    press(&mut cx, handle, "cmd-w");
    cx.update(|cx| assert_eq!(ws.read(cx).open_popover_kind(), None));
    assert_eq!(windows(&mut cx), before_close, "the window stayed");

    // `⇥` puts the focused one in the text as `enter` does: a skill here.
    composer(&mut cx, handle, &ws, "");
    type_text(&mut cx, handle, "/");
    type_text(&mut cx, handle, "release");
    press(&mut cx, handle, "tab");
    cx.update(|cx| assert_eq!(ws.read(cx).composer_text(cx), "/release-model "));

    // The list goes once the caret leaves the word (a space finishes it).
    composer(&mut cx, handle, &ws, "");
    type_text(&mut cx, handle, "/");
    type_text(&mut cx, handle, "as");
    cx.update(|cx| assert!(ws.read(cx).slash_open()));
    type_text(&mut cx, handle, " why");
    frame(&mut cx, handle);
    cx.update(|cx| assert!(!ws.read(cx).slash_open(), "the word is finished"));
    composer(&mut cx, handle, &ws, "");

    // A line that starts with a slash is a command wherever it is sent
    // from: no turn starts for it, and `/mode` opens the same popover from
    // the composer, the palette and the menu bar.
    composer(&mut cx, handle, &ws, "/mode");
    press(&mut cx, handle, "enter");
    cx.update(|cx| {
        assert_eq!(ws.read(cx).conversation.turns().len(), turns);
        assert_eq!(ws.read(cx).open_popover_kind(), Some(Which::Mode));
        assert_eq!(ws.read(cx).composer_text(cx), "", "the line was taken");
    });
    press(&mut cx, handle, "cmd-w");
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_action(
            Box::new(lulu_app::keymap::Do(lulu_app::keymap::Act::Command(
                agent::commands::Builtin::Mode,
            ))),
            cx,
        );
    })
    .unwrap();
    frame(&mut cx, handle);
    cx.update(|cx| assert_eq!(ws.read(cx).open_popover_kind(), Some(Which::Mode)));
    press(&mut cx, handle, "cmd-w");

    // `⇧⇥` in the composer is the composer's own path, and the menu's item
    // takes the same one: each moves the mode on once.
    let mode = cx.update(|cx| ws.read(cx).facts.mode());
    press(&mut cx, handle, "shift-tab");
    let after_key = cx.update(|cx| ws.read(cx).facts.mode());
    assert_ne!(after_key, mode, "the key cycled the mode");
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_action(
            Box::new(lulu_app::keymap::Do(lulu_app::keymap::Act::CycleMode)),
            cx,
        );
    })
    .unwrap();
    let after_menu = cx.update(|cx| ws.read(cx).facts.mode());
    assert_ne!(after_menu, after_key, "the menu item cycled it once more");

    // `?` on an empty composer opens Help, over the window, and is not typed.
    let before = windows(&mut cx);
    type_text(&mut cx, handle, "?");
    cx.update(|cx| assert_eq!(ws.read(cx).composer_text(cx), ""));
    cx.update(|cx| assert!(help_sheet::current(cx).is_some(), "the Help sheet opened"));
    assert_eq!(windows(&mut cx), before, "no window of its own");
    // `esc` closes it (with the filter empty), and the composer has the keys
    // back.
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    cx.update(|cx| {
        assert!(
            help_sheet::current(cx).is_none(),
            "esc closed the Help sheet"
        );
    });

    // `/` in the middle of a message is typed.
    type_text(&mut cx, handle, "see a/b");
    cx.update(|cx| {
        assert!(ws.read(cx).palette().is_none());
        assert_eq!(ws.read(cx).composer_text(cx), "see a/b");
    });

    // Elsewhere `?` is typed.
    type_text(&mut cx, handle, "?");
    cx.update(|cx| assert_eq!(ws.read(cx).composer_text(cx), "see a/b?"));
    cx.update(|cx| assert!(help_sheet::current(cx).is_none(), "no sheet"));

    // `⌘B` hides the sidebar and shows it again.
    press(&mut cx, handle, "cmd-b");
    let shell = cx.update(|cx| ws.read(cx).shell().expect("the window's shell"));
    cx.update(|cx| assert!(shell.read(cx).dock().is_hidden()));
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("sidebar").is_none());
    })
    .unwrap();
    press(&mut cx, handle, "cmd-b");
    cx.update(|cx| assert!(!shell.read(cx).dock().is_hidden()));

    // `⌘N` is the window's: a window with no agents behind it says so, once.
    press(&mut cx, handle, "cmd-n");
    press(&mut cx, handle, "cmd-n");
    cx.update(|cx| {
        let says: Vec<&String> = ws
            .read(cx)
            .notices
            .iter()
            .filter(|notice| notice.starts_with("Sessions start"))
            .collect();
        assert_eq!(says.len(), 1, "{says:?}");
    });

    // The window's corner has the Help button.
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("help-button").is_some());
    })
    .unwrap();

    // The composer's `+` holds the slash commands: the `/` list, which `⌘W`
    // closes before the session; the palette too.
    composer(&mut cx, handle, &ws, "");
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("composer-add", cx);
        window.render_frame(cx);
        window.click("popover-row-add-commands", cx);
    })
    .unwrap();
    cx.update(|cx| assert!(ws.read(cx).slash_open(), "the Add menu's entry"));
    press(&mut cx, handle, "cmd-w");
    cx.update(|cx| assert!(!ws.read(cx).slash_open(), "⌘W closes the / list first"));
    press(&mut cx, handle, "cmd-k");
    press(&mut cx, handle, "cmd-w");
    cx.update(|cx| {
        assert!(
            ws.read(cx).palette().is_none(),
            "⌘W closes the palette first"
        );
    });
}

/// The Help board and its sections, on the main window.
pub(crate) fn help(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        lulu_app::keymap::bind(cx);
        cx.set_global(catalog());
        if !dark {
            lulu_app::theme::set_dark(false, None, cx);
        }
    });
    let (handle, _) = workspace(&mut cx);
    cx.update(|cx| help_sheet::open(Section::Keys, cx));
    frame(&mut cx, handle);
    let help = cx
        .update(|cx| help_sheet::current(cx))
        .expect("Help opens on the main window");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        for part in ["help", "help-sections", "help-search", "help-list"] {
            assert!(window.try_find(part).is_some(), "{part}");
        }
        // Every binding of the keymap is a row of the drawn Keys section,
        // the key first, by context and place (the keymap's own order).
        for context in lulu_app::keymap::Context::ALL {
            for (at, binding) in lulu_app::keymap::BINDINGS
                .iter()
                .filter(|binding| binding.context == context)
                .enumerate()
            {
                assert!(
                    window.try_find((context.name(), at)).is_some(),
                    "{} {} is not drawn in Help",
                    context.name(),
                    binding.label()
                );
            }
        }
        assert!(window.try_find("about").is_none());
    })
    .unwrap();

    // The search field has the keyboard from the first frame, so a letter
    // narrows the lists at once: the rows whose words hold what is typed.
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(help.read(cx).search_focused(window, cx), "letters search");
    })
    .unwrap();
    type_text(&mut cx, handle, "review");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(help.read(cx).query(), "review", "typed in the field");
        assert!(window.try_find(("Composer", 0usize)).is_some());
        assert!(window.try_find(("Question", 0usize)).is_none());
        assert!(window.try_find(("Sessions", 0usize)).is_none());
    })
    .unwrap();
    // `esc` clears the search before it closes the sheet; a section change
    // clears it too.
    press(&mut cx, handle, "escape");
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(help.read(cx).query(), "");
        assert!(window.try_find(("Question", 0usize)).is_some());
        help.update(cx, |help, cx| help.set_search("review", window, cx));
        window.click(("help-section", 1usize), cx);
        assert_eq!(help.read(cx).query(), "", "a section starts unsearched");
        window.click(("help-section", 0usize), cx);
    })
    .unwrap();
    assert!(
        cx.update(|cx| help_sheet::current(cx).is_some()),
        "the first esc cleared the search and left the sheet up"
    );
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-help", dark),
    );

    // The sections: Commands, What each tool does, About.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("help-section", 1usize), cx);
        assert_eq!(help.read(cx).section(), Section::Commands);
        assert!(window.try_find(("command", 0usize)).is_some());
        assert!(window.try_find("help-search").is_some());
        assert!(
            window.try_find("help-filter").is_none(),
            "the page has no filter of its own: the one search field is the sheet's"
        );
        window.click(("help-section", 2usize), cx);
        assert_eq!(help.read(cx).section(), Section::Tools);
        assert!(window.try_find(("tool", 2usize)).is_some(), "three tools");
        assert!(window.try_find(("tool", 3usize)).is_none());
    })
    .unwrap();
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-help-tools", dark),
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("help-section", 3usize), cx);
        assert_eq!(help.read(cx).section(), Section::About);
        assert!(window.try_find("mark").is_some(), "the mark");
        assert!(
            window.try_find("third-party-notices").is_some(),
            "the notices line"
        );
        assert!(
            window.try_find("help-search").is_some(),
            "About has the search field too, for the other sections"
        );
    })
    .unwrap();
    save(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-help-about", dark),
    );
    a_query_finds_keys_commands_and_tools_together(&mut cx, handle, &help, out, dark);
}

/// One search narrows Keys, Commands and What each tool does together, each
/// under its section's heading, whichever section is on show; About is not
/// searched; `esc` clears the search and then closes the sheet.
fn a_query_finds_keys_commands_and_tools_together(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    help: &Entity<help_sheet::HelpSheet>,
    out: &Path,
    dark: bool,
) {
    // The sheet is on About: a search leaves it for the rows it found.
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(help.read(cx).section(), Section::About);
        assert!(window.try_find("about").is_some());
        help.update(cx, |help, cx| help.set_search("settings", window, cx));
    })
    .unwrap();
    frame(cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("about").is_none(), "About is not searched");
        // `/settings` and the key that opens Settings, from the one field.
        let keys = lulu_app::help::key_groups("settings");
        assert!(!keys.is_empty(), "a key holds the word");
        for (context, _) in &keys {
            assert!(
                window.try_find((context.name(), 0usize)).is_some(),
                "{} keys are listed",
                context.name()
            );
        }
        let commands = lulu_app::help::command_rows("settings");
        let at = commands.iter().position(|row| row.name == "/settings");
        let at = at.expect("the command holds the word");
        assert!(window.try_find(("command", at)).is_some(), "/settings");
        assert!(window.try_find("help-nothing").is_none());
    })
    .unwrap();

    // A key by its spelling, a tool by a word of its description.
    cx.update_window(handle.into(), |_, window, cx| {
        help.update(cx, |help, cx| help.set_search("⌘O", window, cx));
    })
    .unwrap();
    frame(cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        let keys = lulu_app::help::key_groups("⌘O");
        assert!(keys
            .iter()
            .flat_map(|(_, keys)| keys)
            .any(|key| key.label() == "⌘O"));
        assert!(window.try_find((keys[0].0.name(), 0usize)).is_some());
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        help.update(cx, |help, cx| help.set_search("diff", window, cx));
    })
    .unwrap();
    frame(cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find(("tool", 0usize)).is_some(), "Edit: a diff");
        assert!(window.try_find(("tool", 1usize)).is_none());
    })
    .unwrap();

    // Nothing matches: a line says so.
    cx.update_window(handle.into(), |_, window, cx| {
        help.update(cx, |help, cx| help.set_search("zzzz", window, cx));
    })
    .unwrap();
    frame(cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("help-nothing").is_some());
        assert!(window.try_find(("tool", 0usize)).is_none());
    })
    .unwrap();

    // The board: the three lists together under their section's heading.
    cx.update_window(handle.into(), |_, window, cx| {
        help.update(cx, |help, cx| help.set_search("file", window, cx));
    })
    .unwrap();
    save(
        cx,
        handle,
        out,
        &super::golden::named("app-help-search", dark),
    );

    // `esc` clears the search, the About section is back, and the next `esc`
    // closes the sheet.
    press(cx, handle, "escape");
    frame(cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        assert_eq!(help.read(cx).query(), "");
        assert!(window.try_find("about").is_some(), "back on About");
    })
    .unwrap();
    assert!(cx.update(|cx| help_sheet::current(cx).is_some()));
    press(cx, handle, "escape");
    assert!(
        cx.update(|cx| help_sheet::current(cx).is_none()),
        "the second esc closes the sheet"
    );
}
