//! Renders the window headlessly (macOS, Metal) from scripted sessions on a
//! held clock, dark and light, and writes the PNGs to `target/screenshots/`
//! for review. Each board of `app.md` §11 is compared with its reference under
//! `docs/design/app-screens/` (`golden`; `-- bless` writes them again), and
//! the checks around them assert that the frame renders and that the window's
//! parts are there. Skipped on other platforms.

#![expect(
    clippy::print_stderr,
    reason = "each PNG written, or the skip, is reported on stderr"
)]
#![cfg_attr(
    unix,
    expect(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "a failed step should fail the run loudly"
    )
)]
// As for the binary (`src/main.rs`): Apple's linker notes the size of GPUI's
// unwind table in a debug build.
#![allow(linker_messages, reason = "ld notes the size of GPUI's unwind table")]
// A board or flow no suite lists is an error, not a check that never runs.
#![deny(dead_code)]

#[cfg(unix)]
#[path = "screenshots/add_menu.rs"]
mod add_menu;
#[cfg(unix)]
#[path = "screenshots/commands.rs"]
mod commands;
#[cfg(unix)]
#[path = "screenshots/context.rs"]
mod context_page;
#[cfg(unix)]
#[path = "screenshots/files.rs"]
mod files;
#[cfg(unix)]
#[path = "screenshots/live.rs"]
mod live;
#[cfg(unix)]
#[path = "screenshots/markdown.rs"]
mod markdown;
#[cfg(unix)]
#[path = "screenshots/meter.rs"]
mod meter;
#[cfg(unix)]
#[path = "screenshots/overlays.rs"]
mod overlays;
#[cfg(unix)]
#[path = "screenshots/palette_help.rs"]
mod palette_help;
#[cfg(unix)]
#[path = "screenshots/review.rs"]
mod review;
#[cfg(unix)]
#[path = "screenshots/sidebar.rs"]
mod sidebar;
#[cfg(unix)]
#[path = "screenshots/viewer.rs"]
mod viewer;

#[cfg(unix)]
#[path = "screenshots/pinned.rs"]
mod pinned;

#[cfg(unix)]
#[path = "screenshots/worktrees.rs"]
mod worktrees;

#[cfg(unix)]
#[path = "screenshots/boards.rs"]
mod boards;

#[cfg(unix)]
#[path = "screenshots/golden.rs"]
mod golden;

#[cfg(unix)]
#[path = "screenshots/theme.rs"]
mod theme;

#[cfg(unix)]
#[path = "screenshots/composer.rs"]
mod composer;

#[cfg(unix)]
#[path = "screenshots/settings.rs"]
mod settings;

#[cfg(unix)]
#[path = "screenshots/appearance.rs"]
mod appearance;

#[cfg(unix)]
#[path = "screenshots/sheets.rs"]
mod sheets;

#[cfg(unix)]
#[path = "screenshots/kept.rs"]
mod kept;

#[cfg(unix)]
#[path = "screenshots/cards.rs"]
mod cards;

#[cfg(unix)]
#[path = "screenshots/sessions.rs"]
mod sessions;

#[cfg(unix)]
#[path = "screenshots/closing.rs"]
mod closing;

#[cfg(unix)]
#[path = "screenshots/projects.rs"]
mod projects;

#[cfg(unix)]
#[path = "screenshots/trace.rs"]
mod trace;

#[cfg(unix)]
#[path = "screenshots/run_line.rs"]
mod run_line;

#[cfg(unix)]
#[path = "screenshots/neurons.rs"]
mod neurons;

#[cfg(unix)]
#[path = "screenshots/welcome.rs"]
mod welcome;

#[cfg(unix)]
#[path = "screenshots/rail.rs"]
mod rail;

#[cfg(unix)]
#[path = "screenshots/terminal_tab.rs"]
mod terminal_tab;

#[cfg(unix)]
#[path = "screenshots/suites.rs"]
mod suites;

/// `run_until_parked` with what the agent's runtime sent the window
/// meanwhile delivered on this thread (`lulu_app::bridge::settle`): how every
/// board waits for the window.
#[cfg(unix)]
trait Settle {
    fn settle(&self);
}

#[cfg(unix)]
impl Settle for gpui_kit::HeadlessAppContext {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one call, with the runtime's wakes delivered"
    )]
    fn settle(&self) {
        lulu_app::bridge::settle(|| self.run_until_parked());
    }
}

#[cfg(unix)]
mod macos {
    use super::suites::{self, Run, Suite, SUITES};
    use super::{boards, golden, live};
    use std::path::{Path, PathBuf};

    use agent::{AgentEvent, ToolLabel};
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{px, size, AppContext as _, HeadlessAppContext};
    use lulu_app::facts::Facts;
    use lulu_app::sessions::SessionRow;
    use lulu_app::views::SessionView;

    pub(crate) fn context() -> HeadlessAppContext {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            std::sync::Arc::new(lulu_app::assets::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            lulu_app::theme::install(cx);
            // A scrollbar shows under the pointer and after its list
            // scrolled, in every mode, and fades in and out on the wall
            // clock, which the boards' held clock does not hold: a board
            // would catch a thumb part of the way, by how fast the test ran.
            // With no motion and a hold of a day, a thumb shows whole from
            // the frame its list scrolled or the pointer crossed it and
            // stays for the run; one whose list never scrolled shows none.
            gpui_kit::component::Theme::set_scrollbar_mode(
                gpui_kit::component::scroll::ScrollbarMode::Hover,
                cx,
            );
            hold_scrollbars(cx);
            // Every theme change rebuilds the base theme with the app's
            // motion (`Theme::sync_base`): write it again each time.
            cx.observe_global::<gpui_kit::base::Theme>(hold_scrollbars)
                .detach();
        });
        // `HeadlessAppContext::update` flushes no effects, so the observer
        // is switched on only at the next update that does, after the theme
        // notice still pending from `install`. A light pass's `set_dark`
        // before that joined the same notice, which no observer heard: its
        // boards kept the app's fade, on the wall clock. Making an entity is
        // an update that flushes.
        cx.update(|cx| drop(cx.new(|_| ())));
        cx
    }

    /// Write the base theme's scrollbar motion as the boards hold it: no
    /// fade, no slide, no growth, and a hold of a day after a scroll or the
    /// pointer (not `Duration::MAX`: the rest of the hold is a timer). Only
    /// when it differs, so the write does not wake its own observer forever.
    fn hold_scrollbars(cx: &mut gpui_kit::App) {
        let held = gpui_kit::base::ScrollbarMotion::default()
            .with_idle(std::time::Duration::from_hours(24));
        if gpui_kit::base::Theme::global(cx).scrollbar.motion() != held {
            let theme = gpui_kit::base::Theme::global_mut(cx);
            theme.scrollbar = theme.scrollbar.clone().with_motion(held);
        }
    }

    fn text(data: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            data: data.to_string(),
        }
    }

    /// One turn as the agent streams it: a step, the answer in pieces, the
    /// totals, the save, idle.
    fn scripted_turn() -> Vec<AgentEvent> {
        vec![
            AgentEvent::ContextUsage {
                used_tokens: 13_800,
                window_tokens: 32_768,
                split: agent::ContextSplit {
                    system: 1_400,
                    tools: 3_600,
                    messages: 8_800,
                },
            },
            AgentEvent::ToolStart {
                name: "read".to_string(),
                label: ToolLabel {
                    verb: "Read".to_string(),
                    target: agent::model::LabelTarget::Path("clients/app/src/bridge.rs".to_string()),
                },
                args: serde_json::json!({}),
                call_id: "call-1".to_string(),
            },
            AgentEvent::ToolEnd {
                call_id: "call-1".to_string(),
                result: "{\"ok\":true}".to_string(),
                held: None,
            },
            text("The bridge runs the agent on a **tokio runtime** of its own threads. "),
            text("A call is handed over as a future, and the window awaits a oneshot:\n\n"),
            text("```rust\nlet sent = link.bridge.run(async move { op_tx.send(op).await });\n```\n\n"),
            // Inline code in a wrapped paragraph: the shape in which gpui-base
            // 0.6.1 drew the word before a span on a line of its own (fixed
            // upstream in gpui-kit).
            text("Events come back over a `futures` channel and nothing touches an `Entity` here, which keeps the window free of the runtime and the runtime free of the window, so a long line wraps.\n\n"),
            text("- events come back over a `futures` channel\n- nothing touches an `Entity`\n"),
            AgentEvent::Done {
                input_tokens: 13_800,
                output_tokens: 412,
            },
            AgentEvent::TurnIdle,
        ]
    }

    /// The scripted turn's window (`app-turn-dark`, `app-turn-light`): its
    /// parts drawn, written for review and not compared.
    pub(crate) fn capture(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
        if !dark {
            cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
        }
        let model: agent::ModelRef = "omlx:qwen3-coder-30b".parse().unwrap();
        let facts = Facts::new(agent::Config::default(), Some(model));
        let mut workspace_entity = None;
        let handle = cx
            .open_window(
                size(px(lulu_app::WINDOW_SIZE.0), px(lulu_app::WINDOW_SIZE.1)),
                |window, cx| {
                    let workspace = cx.new(|cx| {
                        let mut session_view = SessionView::new(
                            None,
                            None,
                            facts,
                            PathBuf::from("/Users/you/lulu-coding-agent"),
                            window,
                            cx,
                        );
                        // The footer's time reads the same on every run.
                        session_view.hold_clock_still();
                        session_view.set_sessions(
                            vec![
                                SessionRow {
                                    tree: None,
                                    id: "s-2".to_string(),
                                    title: "how does the bridge hand calls over?".to_string(),
                                    when: "just now".to_string(),
                                    age: lulu_app::sessions::Age::Today,
                                    at: chrono::DateTime::UNIX_EPOCH + chrono::Duration::days(1),
                                    pinned: None,
                                },
                                SessionRow {
                                    tree: None,
                                    id: "s-1".to_string(),
                                    title: "map the shell card code".to_string(),
                                    when: "yesterday".to_string(),
                                    age: lulu_app::sessions::Age::Yesterday,
                                    at: chrono::DateTime::UNIX_EPOCH,
                                    pinned: None,
                                },
                            ],
                            Some("s-2".to_string()),
                        );
                        session_view.begin_turn("how does the bridge hand calls over?", cx);
                        session_view.apply_events(scripted_turn(), cx);
                        session_view
                    });
                    workspace_entity = Some(workspace.clone());
                    let shell = lulu_app::views::Shell::over(workspace, window, cx);
                    cx.new(|cx| Root::new(shell, window, cx))
                },
            )
            .unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            for part in [
                "workspace",
                "sidebar",
                "transcript",
                "composer",
                "send",
                "tray",
                "meter",
            ] {
                assert!(window.try_find(part).is_some(), "{part} is drawn");
            }
            assert!(
                window.try_find(("user", 0usize)).is_some(),
                "your message is drawn"
            );
            assert!(
                window.try_find(("answer", 2usize)).is_some(),
                "the answer is drawn"
            );
            assert!(
                window.try_find(("session", 0usize)).is_some(),
                "a session row"
            );
        })
        .unwrap();
        let workspace = workspace_entity.unwrap();
        cx.update(|cx| {
            let session_view = workspace.read(cx);
            assert!(
                !session_view.conversation.running(),
                "the scripted turn ended"
            );
            assert_eq!(session_view.facts.percent(), Some(42));
        });
        let image = cx
            .capture_screenshot(handle.into())
            .expect("Metal rendering");
        let path = out.join(format!("{}.png", golden::named("app-turn", dark)));
        image.save(&path).unwrap();
        eprintln!("wrote {}", path.display());
    }

    /// A reader at the end who unfolds a run of reads sees the row they
    /// clicked stay where it was, its reads under it, rather than the view
    /// following the new end (§9.4).
    pub(crate) fn an_unfolded_row_stays_under_the_pointer(mut cx: HeadlessAppContext) {
        let facts = Facts::new(agent::Config::default(), None);
        let mut workspace_entity = None;
        let handle = cx
            .open_window(size(px(1100.), px(640.)), |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut session_view =
                        SessionView::new(None, None, facts, PathBuf::from("/tmp/x"), window, cx);
                    session_view.begin_turn("read them", cx);
                    let mut events = vec![text(&"A line of the answer.\n\n".repeat(40))];
                    for (id, path) in [("a", "a.rs"), ("b", "b.rs"), ("c", "c.rs")] {
                        events.push(boards::read(id, path));
                        events.push(boards::read_end(id, 10));
                    }
                    events.push(text("Read."));
                    session_view.apply_events(events, cx);
                    session_view
                });
                workspace_entity = Some(workspace.clone());
                let shell = lulu_app::views::Shell::over(workspace, window, cx);
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .unwrap();
        let workspace = workspace_entity.unwrap();
        let list = cx.update(|cx| workspace.read(cx).transcript.list().clone());
        let fold = ("fold", 2usize);
        let top = |cx: &mut HeadlessAppContext| {
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                window.find(fold).bounds().top()
            })
            .unwrap()
        };
        let before = top(&mut cx);
        cx.update(|cx| {
            assert!(
                list.read(cx).is_following_tail(),
                "the reader is at the end"
            );
        });
        cx.update_window(handle.into(), |_, window, cx| window.click(fold, cx))
            .unwrap();
        let after = top(&mut cx);
        assert_eq!(after, before, "the clicked row did not move");
        cx.update(|cx| {
            assert_eq!(
                workspace.read(cx).transcript.row_count(),
                7,
                "its three reads came in"
            );
            assert!(
                list.read(cx).is_scrolled_up(),
                "the new end is below, and the way to it is offered"
            );
        });
    }

    /// A reader at the end follows what streams in; one who scrolled up to
    /// read stays where they are, with a button to come back (§9.4).
    pub(crate) fn a_reader_who_scrolled_up_stays_there(mut cx: HeadlessAppContext) {
        let facts = Facts::new(agent::Config::default(), None);
        let mut workspace_entity = None;
        let handle = cx
            .open_window(size(px(1100.), px(640.)), |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut session_view =
                        SessionView::new(None, None, facts, PathBuf::from("/tmp/x"), window, cx);
                    session_view.begin_turn("a long answer", cx);
                    session_view
                        .apply_events(vec![text(&"A line of the answer.\n\n".repeat(80))], cx);
                    session_view
                });
                workspace_entity = Some(workspace.clone());
                let shell = lulu_app::views::Shell::over(workspace, window, cx);
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .unwrap();
        let workspace = workspace_entity.unwrap();
        let render = |cx: &mut HeadlessAppContext| {
            cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
                .unwrap();
        };
        let list = cx.update(|cx| workspace.read(cx).transcript.list().clone());
        render(&mut cx);
        render(&mut cx);
        cx.update(|cx| {
            assert!(
                list.read(cx).is_following_tail(),
                "the view follows the answer down"
            );
            assert!(!list.read(cx).is_scrolled_up());
        });
        // The reader scrolls back to the top; more text streams in.
        cx.update(|cx| {
            list.update(cx, |list, cx| {
                list.scroll_to_item(0, cx);
            });
        });
        render(&mut cx);
        cx.update(|cx| {
            workspace.update(cx, |session_view, cx| {
                session_view.apply_events(vec![text("More.\n\n")], cx);
            });
        });
        render(&mut cx);
        render(&mut cx);
        cx.update(|cx| {
            assert!(
                !list.read(cx).is_following_tail(),
                "the reader stays where they scrolled"
            );
            assert!(
                list.read(cx).is_scrolled_up(),
                "and the way back is offered"
            );
        });
        // The way back: the view follows again.
        cx.update(|cx| {
            list.update(cx, lulu_app::views::ScrollerState::scroll_to_end);
        });
        render(&mut cx);
        cx.update(|cx| assert!(list.read(cx).is_following_tail()));
    }

    /// The run: what is one to a process first, then the suites the first
    /// word names (a suite or a group of them; none: every suite), all their
    /// boards in dark, then in light, then their flows. `bless` after a
    /// selector writes the references that differ; `bless` alone draws every
    /// board, and no flow, and writes them.
    pub(crate) fn run(words: &[String]) {
        // One run at a time on the boards' fixed folder; held to the end.
        let _turn = golden::lock();
        golden::guards();
        // What a board reads under `~` is the fixture's, not the developer's.
        golden::user_home();
        // Every board and flow reads the scratch Lulu home, never the
        // user's own: a plugin installed there (a search plugin is a choice
        // on the Web search page) would change what the boards draw.
        live::process_home();
        // `cargo test -p lulu-app --test screenshots -- [<suite>] bless`:
        // render again and write the references that changed.
        let blessing = words.last().is_some_and(|word| word == "bless");
        if blessing {
            golden::bless();
        }
        let selector = words.first().filter(|word| *word != "bless");
        let chosen: Vec<&Suite> =
            selector.map_or_else(|| SUITES.iter().collect(), |name| suites::chosen(name));
        let checks = || chosen.iter().flat_map(|suite| suite.checks);
        let out = golden::out_dir();
        for dark in [true, false] {
            for check in checks() {
                match check.run {
                    Run::Board(board) => {
                        say(check.name, dark);
                        board(context(), &out, dark);
                    }
                    Run::Boards(boards) => {
                        say(check.name, dark);
                        boards(context, &out, dark);
                    }
                    Run::Flow(_) | Run::Flows(_) => {}
                }
            }
        }
        // `-- bless` alone writes the references, which only boards draw: it
        // runs no flow.
        if blessing && selector.is_none() {
            golden::finish(true);
            return;
        }
        for check in checks() {
            match check.run {
                Run::Flow(flow) => {
                    say(check.name, true);
                    flow(context());
                }
                Run::Flows(flows) => {
                    say(check.name, true);
                    flows(context);
                }
                Run::Board(_) | Run::Boards(_) => {}
            }
        }
        // A run of every suite also asks that every board was drawn.
        golden::finish(selector.is_none());
    }

    /// The check `name` said on stderr before it runs, so that a check that
    /// fails is the last one named.
    fn say(name: &str, dark: bool) {
        eprintln!("check {name} ({})", if dark { "dark" } else { "light" });
    }
}

fn main() {
    // First, as in the app's own `main`: the review pane's commit runs in the
    // OS sandbox, whose launcher is this binary (`docs/design/sandbox.md`).
    lulu_sdk::capabilities::io::sandbox::enter();
    // The words after `--`; a flag of cargo's (`--nocapture`) is not one.
    let words: Vec<String> = std::env::args()
        .skip(1)
        .filter(|word| !word.starts_with('-'))
        .collect();
    // The table is checked on every Unix, and `-- list` prints it there.
    #[cfg(unix)]
    {
        suites::no_check_is_listed_twice();
        suites::every_group_names_suites();
        if words.first().is_some_and(|word| word == "list") {
            suites::list();
            return;
        }
    }
    // Built on every Unix, so that a method the boards call is checked on
    // Linux too, and run on macOS alone, where the references are drawn.
    #[cfg(unix)]
    let boards = macos::run;
    #[cfg(not(unix))]
    let boards = |_: &[String]| {};
    if cfg!(target_os = "macos") {
        boards(&words);
    } else {
        eprintln!("screenshots: skipped; no headless renderer on this platform");
    }
}
