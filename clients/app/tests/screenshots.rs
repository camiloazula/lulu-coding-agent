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
    use super::{
        add_menu, appearance, boards, cards, closing, commands, composer, context_page, files,
        golden, kept, live, markdown, meter, neurons, overlays, palette_help, pinned, projects,
        rail, run_line, sessions, settings, sheets, sidebar, terminal_tab, theme, trace, viewer,
        welcome, worktrees,
    };
    use std::path::PathBuf;

    use agent::{AgentEvent, ToolLabel};
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{px, size, AppContext as _, HeadlessAppContext};
    use lulu_app::facts::Facts;
    use lulu_app::sessions::SessionRow;
    use lulu_app::views::SessionView;

    fn context() -> HeadlessAppContext {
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

    fn out_dir() -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
            // Inline code in a wrapped paragraph: the shape in which #451 saw
            // gpui-base 0.6.1 draw the word before a span on a line of its own
            // (fixed by longbridge/gpui-kit#3046).
            text("Events come back over a `futures` channel and nothing touches an `Entity` here, which keeps the window free of the runtime and the runtime free of the window, so a long line wraps.\n\n"),
            text("- events come back over a `futures` channel\n- nothing touches an `Entity`\n"),
            AgentEvent::Done {
                input_tokens: 13_800,
                output_tokens: 412,
            },
            AgentEvent::TurnIdle,
        ]
    }

    fn capture(name: &str, dark: bool) {
        let mut cx = context();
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
                        let mut ws = SessionView::new(
                            None,
                            None,
                            facts,
                            PathBuf::from("/Users/you/lulu-coding-agent"),
                            window,
                            cx,
                        );
                        // The footer's time reads the same on every run.
                        ws.hold_clock_still();
                        ws.set_sessions(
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
                        ws.begin_turn("how does the bridge hand calls over?", cx);
                        ws.apply_events(scripted_turn(), cx);
                        ws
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
            let ws = workspace.read(cx);
            assert!(!ws.conversation.running(), "the scripted turn ended");
            assert_eq!(ws.facts.percent(), Some(42));
        });
        let image = cx
            .capture_screenshot(handle.into())
            .expect("Metal rendering");
        let path = out_dir().join(format!("{name}.png"));
        image.save(&path).unwrap();
        eprintln!("wrote {}", path.display());
    }

    /// A reader at the end who unfolds a run of reads sees the row they
    /// clicked stay where it was, its reads under it, rather than the view
    /// following the new end (§9.4).
    fn an_unfolded_row_stays_under_the_pointer() {
        let mut cx = context();
        let facts = Facts::new(agent::Config::default(), None);
        let mut workspace_entity = None;
        let handle = cx
            .open_window(size(px(1100.), px(640.)), |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut ws =
                        SessionView::new(None, None, facts, PathBuf::from("/tmp/x"), window, cx);
                    ws.begin_turn("read them", cx);
                    let mut events = vec![text(&"A line of the answer.\n\n".repeat(40))];
                    for (id, path) in [("a", "a.rs"), ("b", "b.rs"), ("c", "c.rs")] {
                        events.push(boards::read(id, path));
                        events.push(boards::read_end(id, 10));
                    }
                    events.push(text("Read."));
                    ws.apply_events(events, cx);
                    ws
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
    fn a_reader_who_scrolled_up_stays_there() {
        let mut cx = context();
        let facts = Facts::new(agent::Config::default(), None);
        let mut workspace_entity = None;
        let handle = cx
            .open_window(size(px(1100.), px(640.)), |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut ws =
                        SessionView::new(None, None, facts, PathBuf::from("/tmp/x"), window, cx);
                    ws.begin_turn("a long answer", cx);
                    ws.apply_events(vec![text(&"A line of the answer.\n\n".repeat(80))], cx);
                    ws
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
            workspace.update(cx, |ws, cx| ws.apply_events(vec![text("More.\n\n")], cx));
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

    /// The eleven boards of `app.md` §11 (the Light board is Done with its
    /// diff inline), each in dark and light, and the Approval board's second
    /// picture: rendered from scripted sessions on a held clock and compared
    /// with `docs/design/app-screens/`.
    fn boards() {
        for dark in [true, false] {
            let out = out_dir();
            sessions::empty_board(context(), &out, dark);
            welcome::workspace_menu_board(context(), &out, dark);
            boards::working(context(), &out, dark);
            boards::working_pane(context(), &out, dark);
            boards::job_wait(context(), &out, dark);
            boards::job_wait_pane(context(), &out, dark);
            boards::done_board(context(), &out, dark, false);
            boards::done_board(context(), &out, dark, true);
            boards::done_board_large(context(), &out, dark);
            if dark {
                boards::an_image_shows_after_resume(context());
            }
            boards::done_pane(context(), &out, dark);
            terminal_tab::board(context(), &out, dark);
            cards::approval_board(context(), &out, dark);
            cards::approval_risky_card(context(), &out, dark);
            sessions::approval_board(context(), &out, dark);
            closing::ask_board(context(), &out, dark);
            projects::dialog_board(context(), &out, dark);
            projects::open_board(context(), &out, dark);
            composer::model_popover(
                context(),
                &out,
                dark,
                &golden::named("app-model-popover", dark),
            );
            composer::effort_popover(
                context(),
                &out,
                dark,
                &golden::named("app-effort-popover", dark),
            );
            composer::provider_popover(
                context(),
                &out,
                dark,
                &golden::named("app-provider-popover", dark),
            );
            composer::long_model_board(context(), &out, dark);
            composer::attachments(context(), &out, dark);
            add_menu::board(context(), &out, dark);
            meter::board(context(), &out, dark);
            if dark {
                meter::closing_and_command(context());
            }
            cards::states_board(context(), &out, dark);
            palette_help::palette(context(), &out, dark);
            settings::providers(context(), &out, dark);
            settings::defaults(context(), &out, dark);
            settings::editor(context(), &out, dark);
            settings::security_boards(context(), &out, dark);
            settings::security_sandbox_off_board(context(), &out, dark);
            context_page::board(context(), &out, dark);
            appearance::boards(context, &out, dark);
            sheets::plugins_board(context(), &out, dark);
            sheets::plugins_empty_board(context(), &out, dark);
            sheets::plugins_keys_board(context(), &out, dark);
            sheets::skills_board(context(), &out, dark);
            sheets::skills_crowded_board(context(), &out, dark);
            palette_help::help(context(), &out, dark);
            files::board(context(), &out, dark);
            markdown::board(context(), &out, dark);
            viewer::board(context(), &out, dark);
            trace::boards(context, &out, dark);
            rail::boards(context, &out, dark);
            run_line::running_board(context(), &out, dark);
            run_line::waiting_board(context(), &out, dark);
            run_line::failed_board(context(), &out, dark);
            sidebar_boards(&out, dark);
        }
    }

    /// The sidebar's boards, and the flows that run on real memory.
    fn sidebar_boards(out: &std::path::Path, dark: bool) {
        sidebar::boards(context(), out, dark, false);
        sidebar::boards(context(), out, dark, true);
        sidebar::arranging_and_searching(context(), out, dark);
        sidebar::workspace_board(context(), out, dark);
        sidebar::selection_board(context(), out, dark);
        pinned::pinned_board(context(), out, dark);
        sidebar::strip_board(context(), out, dark);
        sidebar::archived_board(context(), out, dark);
        sidebar::time_board(context(), out, dark);
    }

    /// The sidebar's flows that draw no board.
    fn sidebar_flows() {
        sidebar::the_sidebar_floats_in_a_narrow_window(context());
        sidebar::the_light_sweeps_a_running_title(context());
        sidebar::the_slot_holds_a_needs_you_icon_else_the_git_icon(context());
        sidebar::a_worktree_that_comes_into_the_list_is_a_folder_to_read(context());
        sidebar::one_reading_of_the_lists_is_one_listing_whatever_the_folders(context());
        sidebar::a_session_through_a_link_is_read_in_the_workspaces_folder(context());
        sidebar::a_long_running_title_is_cut_with_the_light_on_it(context());
        sidebar::the_centre_column_has_the_sidebars_width(context());
        sidebar::the_sidebar_edge_drags(context());
        sidebar::the_panel_toggles(context());
        sidebar::a_top_row_moves_the_window_only_while_held(context());
        sidebar::the_strip_is_the_windows_handle(context());
        sidebar::the_strip_says_where_you_are(context());
        sidebar::the_workspace_header_swaps_its_branch_for_a_menu(context());
        sidebar::a_workspace_collapses_to_its_header(context());
        sidebar::the_list_shows_the_newest_six_and_the_rest_on_request(context());
        sidebar::renaming_and_deleting(context());
        sidebar::renaming_from_the_keyboard(context());
        sidebar::an_open_menu_stays_in_the_window_when_the_text_grows(context());
        sidebar::deleting_the_only_open_session_leaves_an_empty_one(context());
        sidebar::the_rows_say_when_the_sessions_were_saved_and_no_heading_is_drawn(context());
        sidebar::an_open_session_not_in_the_list_yet_can_be_renamed(context());
        sidebar::needs_you_mirrors_what_waits_and_is_gone_when_nothing_does(context());
        sidebar::needs_you_lists_a_session_the_fold_hides(context());
        sidebar::a_click_moves_no_row_and_a_turn_puts_a_session_on_top(context());
        sidebar::archiving_from_the_menu_and_the_key(context());
        sidebar::archive_all_done_asks_once(context());
        sidebar::archive_all_done_reaches_past_the_sidebars_fifty(context());
        sidebar::restoring_from_the_archived_view(context());
        sidebar::search_finds_an_archived_session_and_opening_it_restores_it(context());
        sidebar::switching_to_by_time_and_back(context());
        sidebar::a_crowded_by_time_list_keeps_its_rows_tall(context());
        sidebar::collapsed_workspaces_keep_their_spacing_in_a_crowded_list(context());
        sidebar::plus_on_the_search_row_starts_a_session_in_the_workspace_in_front(context());
        sidebar::ctrl_tab_cycles_the_recent_sessions_across_workspaces(context());
        sidebar::back_and_forward_walk_the_sessions_that_were_in_front(context());
        sidebar::the_grouping_survives_a_relaunch(context());
        sidebar::the_collapse_survives_a_relaunch(context());
        pinned_flows();
        selection_flows();
        worktree_flows();
    }

    /// The navigators' flows: where the rail and the timeline come, a press
    /// and a drag on each, what the rail keeps clear of, its caption and its
    /// dots' words.
    fn rail_flows() {
        rail::it_comes_with_a_second_turn_and_stays_put(context());
        rail::a_press_goes_to_its_turn_and_a_drag_scrubs(context());
        rail::it_keeps_clear_of_the_edges_and_the_controls(context());
        rail::hover_shows_the_caption_and_leaving_hides_it(context());
        rail::the_ticks_say_how_each_turn_stands(context());
        rail::the_timeline_moves_the_plane(context());
        rail::the_timeline_marks_a_span(context());
        rail::hover_goes_when_the_rail_is_put_away(context());
    }

    /// Pinned sessions: the section, its keys and collapse, and Pin and Unpin.
    fn pinned_flows() {
        pinned::a_pinned_session_moves_to_pinned_and_collapses(context());
        pinned::pinning_from_the_menu_and_the_palette(context());
        pinned::the_pinned_collapse_survives_a_relaunch(context());
    }

    /// Selecting sessions in the sidebar, and what is done to the selection.
    fn selection_flows() {
        sidebar::selecting_rows_with_the_pointer_and_the_keyboard(context());
        sidebar::a_mirrored_row_is_selected_with_its_session(context());
        sidebar::ranges_run_over_the_rows_as_drawn_and_replace_each_other(context());
        sidebar::archiving_the_selection_leaves_a_session_in_use(context());
        sidebar::closing_the_selection_leaves_a_session_in_use(context());
        sidebar::deleting_the_selection_asks_once(context());
        sidebar::selecting_in_the_archived_view(context());
    }

    /// A session in a worktree: its row and strip, `⌥⌘N` on a real repository,
    /// what leaving asks and the notice for a worktree that is gone.
    fn worktree_flows() {
        worktrees::a_worktree_session_is_listed_under_its_workspace(context());
        worktrees::alt_cmd_n_starts_a_session_in_its_own_worktree(context());
        worktrees::outside_a_repository_the_ask_is_refused(context());
        worktrees::leaving_a_worktree_asks_only_when_files_are_uncommitted(context());
        worktrees::a_worktree_another_session_is_in_is_never_removed(context());
        worktrees::archive_all_done_removes_the_clean_worktrees_and_counts_the_rest(context());
        worktrees::the_selection_leaves_the_worktrees_as_archive_all_done_does(context());
        worktrees::closing_a_session_that_saved_nothing_removes_its_worktree(context());
        worktrees::opening_a_saved_session_in_a_worktree(context());
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(crate) fn run() {
        // One run at a time on the boards' fixed folder; held to the end.
        let _turn = golden::lock();
        golden::guards();
        // What a board reads under `~` is the fixture's, not the developer's.
        golden::user_home();
        // Every board and flow reads the scratch Lulu home, never the
        // user's own: a plugin installed there (a search plugin is a choice
        // on the Web search page) would change what the boards draw.
        live::process_home();
        // `cargo test -p lulu-app --test screenshots -- bless`: render the
        // boards again and write the references that changed.
        if std::env::args().nth(1).as_deref() == Some("bless") {
            golden::bless();
            boards();
            golden::finish(true);
            return;
        }
        // `-- appearance`: Settings › Appearance's checks and boards.
        if std::env::args().nth(1).as_deref() == Some("appearance") {
            for dark in [true, false] {
                appearance::boards(context, &out_dir(), dark);
            }
            appearance::run(context);
            golden::finish(false);
            return;
        }
        // `-- settings`: the Settings sheet's board and checks, and the sheets'.
        if std::env::args().nth(1).as_deref() == Some("settings") {
            // The boards that read the Lulu home (the sidebar's sessions, the
            // plugins) read the scratch one, never the user's own.
            live::process_home();
            for dark in [true, false] {
                settings::providers(context(), &out_dir(), dark);
                settings::defaults(context(), &out_dir(), dark);
                settings::editor(context(), &out_dir(), dark);
                settings::security_boards(context(), &out_dir(), dark);
                settings::security_sandbox_off_board(context(), &out_dir(), dark);
                context_page::board(context(), &out_dir(), dark);
                context_page::crowded(context(), &out_dir(), dark);
                appearance::boards(context, &out_dir(), dark);
                sheets::plugins_board(context(), &out_dir(), dark);
                sheets::plugins_empty_board(context(), &out_dir(), dark);
                sheets::plugins_keys_board(context(), &out_dir(), dark);
                sheets::skills_board(context(), &out_dir(), dark);
                sheets::skills_crowded_board(context(), &out_dir(), dark);
            }
            settings::run(context, &out_dir());
            context_page::run(context);
            sheets::run(context, &out_dir());
            golden::finish(false);
            return;
        }
        // `-- skills`: Settings › Skills' two boards and its folder flows.
        if std::env::args().nth(1).as_deref() == Some("skills") {
            for dark in [true, false] {
                sheets::skills_board(context(), &out_dir(), dark);
                sheets::skills_crowded_board(context(), &out_dir(), dark);
            }
            sheets::skills_run(context);
            golden::finish(false);
            return;
        }
        // `-- context`: Settings › Context and the meter card's way to it.
        if std::env::args().nth(1).as_deref() == Some("context") {
            for dark in [true, false] {
                context_page::board(context(), &out_dir(), dark);
                context_page::crowded(context(), &out_dir(), dark);
            }
            context_page::run(context);
            golden::finish(false);
            return;
        }
        // `-- kept`: what the app keeps between launches.
        if std::env::args().nth(1).as_deref() == Some("kept") {
            kept::run(context);
            return;
        }
        // `-- commands`: `/status`, `/clear`, `/copy` and `/skills`.
        if std::env::args().nth(1).as_deref() == Some("commands") {
            commands::run(context);
            return;
        }
        // `-- cards`: the question, shell and aside cards and the esc ladder.
        if std::env::args().nth(1).as_deref() == Some("cards") {
            cards::run(context);
            return;
        }
        // `-- files`: the `@` file picker's board and flows.
        if std::env::args().nth(1).as_deref() == Some("files") {
            for dark in [true, false] {
                files::board(context(), &out_dir(), dark);
            }
            files::run(context);
            golden::finish(false);
            return;
        }
        // `-- projects`: the project dialog's flows, Open project, and the
        // `@` picker across a project's folders.
        if std::env::args().nth(1).as_deref() == Some("projects") {
            projects::the_acts_reach_the_dialog(context());
            projects::open_project_shows_the_dialog_before_any_chooser(context());
            projects::open_project_shows_the_dialog_before_any_chooser(context());
            projects::a_save_reaches_the_file_the_sidebar_and_new_agents(context());
            projects::open_project_writes_a_record_only_when_one_is_asked_for(context());
            projects::the_at_picker_lists_every_folder_of_the_project(context());
            golden::finish(false);
            return;
        }
        // `-- sidebar`: the sidebar's boards and flows.
        if std::env::args().nth(1).as_deref() == Some("sidebar") {
            for dark in [true, false] {
                sidebar_boards(&out_dir(), dark);
            }
            sidebar_flows();
            golden::finish(false);
            return;
        }
        // `-- archive`: the Archived board and the archive flows.
        if std::env::args().nth(1).as_deref() == Some("archive") {
            for dark in [true, false] {
                sidebar::archived_board(context(), &out_dir(), dark);
            }
            sidebar::archiving_from_the_menu_and_the_key(context());
            sidebar::archive_all_done_asks_once(context());
            sidebar::archive_all_done_reaches_past_the_sidebars_fifty(context());
            sidebar::archive_all_done_reaches_past_the_sidebars_fifty(context());
            sidebar::restoring_from_the_archived_view(context());
            sidebar::search_finds_an_archived_session_and_opening_it_restores_it(context());
            golden::finish(false);
            return;
        }
        // `-- time`: the By time board, the grouping kept between launches and
        // `ctrl-tab`.
        if std::env::args().nth(1).as_deref() == Some("time") {
            for dark in [true, false] {
                sidebar::time_board(context(), &out_dir(), dark);
            }
            sidebar::switching_to_by_time_and_back(context());
            sidebar::a_crowded_by_time_list_keeps_its_rows_tall(context());
            sidebar::plus_on_the_search_row_starts_a_session_in_the_workspace_in_front(context());
            sidebar::ctrl_tab_cycles_the_recent_sessions_across_workspaces(context());
            sidebar::back_and_forward_walk_the_sessions_that_were_in_front(context());
            sidebar::the_grouping_survives_a_relaunch(context());
            golden::finish(false);
            return;
        }
        // `-- pinned`: the Pinned board and the pin's flows.
        if std::env::args().nth(1).as_deref() == Some("pinned") {
            for dark in [true, false] {
                pinned::pinned_board(context(), &out_dir(), dark);
            }
            pinned_flows();
            golden::finish(false);
            return;
        }
        // `-- selection`: the Selection board and what is done to a selection.
        if std::env::args().nth(1).as_deref() == Some("selection") {
            for dark in [true, false] {
                sidebar::selection_board(context(), &out_dir(), dark);
            }
            selection_flows();
            golden::finish(false);
            return;
        }
        // `-- worktree`: a session in a worktree.
        if std::env::args().nth(1).as_deref() == Some("worktree") {
            worktree_flows();
            return;
        }
        // `-- rows`: a session's row on real memory: its keys, rename, delete,
        // the words of the rows with no day heading.
        if std::env::args().nth(1).as_deref() == Some("rows") {
            sidebar::renaming_from_the_keyboard(context());
            sidebar::renaming_and_deleting(context());
            sidebar::deleting_the_only_open_session_leaves_an_empty_one(context());
            sidebar::the_rows_say_when_the_sessions_were_saved_and_no_heading_is_drawn(context());
            sidebar::an_open_session_not_in_the_list_yet_can_be_renamed(context());
            return;
        }
        // `-- meter`: the context meter's card board, its ring and its bar.
        if std::env::args().nth(1).as_deref() == Some("meter") {
            for dark in [true, false] {
                meter::board(context(), &out_dir(), dark);
            }
            meter::closing_and_command(context());
            golden::finish(false);
            return;
        }
        // `-- add`: the composer's `+`, its Add menu and its submenus.
        if std::env::args().nth(1).as_deref() == Some("add") {
            for dark in [true, false] {
                add_menu::board(context(), &out_dir(), dark);
            }
            add_menu::run(context);
            sheets::the_add_menus_plugins_reach_the_file_and_settings(context());
            golden::finish(false);
            return;
        }
        // `-- switchers`: the tray's provider, model and effort menus: their
        // boards, the clicks and keys, and where they sit; and the tray with a
        // long model id (`app-tray-long-model`). `-- switchers bless` writes
        // their references.
        if std::env::args().nth(1).as_deref() == Some("switchers") {
            if std::env::args().nth(2).as_deref() == Some("bless") {
                golden::bless();
            }
            for dark in [true, false] {
                for (board, name) in [
                    (
                        composer::model_popover as fn(_, &std::path::Path, bool, &str),
                        "app-model-popover",
                    ),
                    (composer::provider_popover, "app-provider-popover"),
                    (composer::effort_popover, "app-effort-popover"),
                ] {
                    board(context(), &out_dir(), dark, &golden::named(name, dark));
                }
                composer::long_model_board(context(), &out_dir(), dark);
            }
            composer::run(context);
            overlays::run(context);
            golden::finish(false);
            return;
        }
        // `-- viewer`: the File viewer board and its clicks.
        if std::env::args().nth(1).as_deref() == Some("viewer") {
            for dark in [true, false] {
                viewer::board(context(), &out_dir(), dark);
            }
            viewer::clicks_open_the_viewer(context());
            golden::finish(false);
            return;
        }
        // `-- markdown`: the Markdown board and the column's measure.
        if std::env::args().nth(1).as_deref() == Some("markdown") {
            for dark in [true, false] {
                markdown::board(context(), &out_dir(), dark);
            }
            markdown::the_column_and_the_composer_share_a_measure(context());
            golden::finish(false);
            return;
        }
        // `-- scroll`: where the transcript keeps the reader.
        if std::env::args().nth(1).as_deref() == Some("scroll") {
            a_reader_who_scrolled_up_stays_there();
            an_unfolded_row_stays_under_the_pointer();
            return;
        }
        // `-- trace`: the Trace view's boards and flows.
        if std::env::args().nth(1).as_deref() == Some("trace") {
            for dark in [true, false] {
                trace::boards(context, &out_dir(), dark);
            }
            trace::the_switch_and_its_key_change_the_view(context());
            trace::a_click_chooses_and_opens_and_the_ground_pans(context());
            trace::reading_a_node(context());
            trace::asides_far_search_and_gone(context());
            trace::one_walk_one_selection(context());
            trace::every_way_in_keeps_one_selection(context());
            trace::a_call_is_one_call_across_turns(context());
            trace::reading_what_was_sent(context());
            trace::the_facts_never_break_a_word(context());
            trace::the_zoom_steps_fits_and_follows(context());
            trace::a_press_on_the_plane_takes_the_keys_from_the_composer(context());
            cards::the_trace_plane_hears_esc_and_leaves_the_question_its_keys(context());
            trace::three_hundred_nodes(context());
            trace::forty_turns_idle(context());
            trace::a_running_turn_after_forty(context());
            golden::finish(false);
            return;
        }
        // `-- walk`: the walk and the one selection's flows alone.
        if std::env::args().nth(1).as_deref() == Some("walk") {
            trace::one_walk_one_selection(context());
            trace::every_way_in_keeps_one_selection(context());
            trace::a_call_is_one_call_across_turns(context());
            trace::reading_what_was_sent(context());
            trace::the_facts_never_break_a_word(context());
            return;
        }
        // `-- rail`: the turn rail's boards and flows, in both views.
        if std::env::args().nth(1).as_deref() == Some("rail") {
            for dark in [true, false] {
                rail::boards(context, &out_dir(), dark);
            }
            rail_flows();
            golden::finish(false);
            return;
        }
        // `-- terminal`: the Terminal tab's board alone; `-- terminal bless`
        // writes its references.
        if std::env::args().nth(1).as_deref() == Some("terminal") {
            if std::env::args().nth(2).as_deref() == Some("bless") {
                golden::bless();
            }
            for dark in [true, false] {
                terminal_tab::board(context(), &out_dir(), dark);
            }
            golden::finish(false);
            return;
        }
        // `-- long`: the 2,000-step board alone, its numbers on stderr (not
        // compared).
        if std::env::args().nth(1).as_deref() == Some("long") {
            boards::two_thousand_steps(context(), &out_dir(), true);
            return;
        }
        // `-- job`: the two boards of a `wait` on a background job
        // (`app-job-wait`, `app-job-wait-pane`); `-- job bless` writes their
        // references.
        if std::env::args().nth(1).as_deref() == Some("job") {
            if std::env::args().nth(2).as_deref() == Some("bless") {
                golden::bless();
            }
            for dark in [true, false] {
                boards::job_wait(context(), &out_dir(), dark);
                boards::job_wait_pane(context(), &out_dir(), dark);
            }
            golden::finish(false);
            return;
        }
        // `-- line`: the running line's boards, where it lies and what it costs.
        if std::env::args().nth(1).as_deref() == Some("line") {
            for dark in [true, false] {
                run_line::running_board(context(), &out_dir(), dark);
                run_line::waiting_board(context(), &out_dir(), dark);
                run_line::failed_board(context(), &out_dir(), dark);
            }
            run_line::the_line_spans_the_column(context());
            run_line::the_red_goes_out_and_the_line_follows_the_front(context());
            run_line::only_the_line_asks_for_frames(context());
            run_line::the_live_mark_is_the_critter_and_each_phase_plays_its_scene(context());
            run_line::the_live_mark_moves_with_the_clock_and_stands_still_without_it(context());
            run_line::the_toggles_answer_while_a_turn_runs(context());
            golden::finish(false);
            return;
        }
        // `-- neurons`: the field under an empty session, its boards and what it
        // costs.
        if std::env::args().nth(1).as_deref() == Some("neurons") {
            for dark in [true, false] {
                sessions::empty_board(context(), &out_dir(), dark);
            }
            neurons::the_neurons_move_alone(context());
            neurons::the_neurons_go_with_the_first_message(context());
            neurons::a_held_clock_holds_the_neurons_still(context());
            golden::finish(false);
            return;
        }
        // `-- welcome`: the welcome's boards and flows.
        if std::env::args().nth(1).as_deref() == Some("welcome") {
            for dark in [true, false] {
                sessions::empty_board(context(), &out_dir(), dark);
                welcome::workspace_menu_board(context(), &out_dir(), dark);
            }
            welcome::the_setup_row_tells_where_the_session_is(context());
            welcome::the_menus_open_fully_with_the_composer_in_the_middle(context());
            welcome::the_welcome_stays_beside_the_pane(context());
            welcome::choosing_another_workspace_moves_the_empty_session(context());
            welcome::ticking_new_worktree_moves_the_session_into_one_and_back(context());
            welcome::outside_a_repository_the_box_is_disabled(context());
            welcome::a_move_carries_the_images_and_pastes_and_the_caret_goes_to_the_end(context());
            welcome::text_typed_while_the_start_is_pending_goes_along(context());
            welcome::a_session_used_while_the_start_is_pending_is_left_as_it_is(context());
            welcome::one_move_is_on_its_way_at_a_time(context());
            welcome::an_empty_session_with_a_draft_is_not_reused(context());
            welcome::a_start_already_on_its_way_takes_the_carry(context());
            welcome::a_long_workspace_name_is_cut_before_it_pushes_the_box_out(context());
            welcome::the_slash_list_keeps_its_side_while_typed_to(context());
            welcome::a_move_carries_the_images_and_pastes_and_the_caret_goes_to_the_end(context());
            welcome::text_typed_while_the_start_is_pending_goes_along(context());
            welcome::a_session_used_while_the_start_is_pending_is_left_as_it_is(context());
            welcome::one_move_is_on_its_way_at_a_time(context());
            welcome::an_empty_session_with_a_draft_is_not_reused(context());
            welcome::a_start_already_on_its_way_takes_the_carry(context());
            welcome::a_long_workspace_name_is_cut_before_it_pushes_the_box_out(context());
            welcome::the_slash_list_keeps_its_side_while_typed_to(context());
            golden::finish(false);
            return;
        }
        // `-- trace-cost`: what a frame of the Trace plane costs, alone.
        if std::env::args().nth(1).as_deref() == Some("trace-cost") {
            trace::three_hundred_nodes(context());
            trace::forty_turns_idle(context());
            trace::a_running_turn_after_forty(context());
            return;
        }
        if std::env::args().nth(1).as_deref() == Some("live") {
            live::turn(context(), out_dir());
            return;
        }
        // `-- sessions`: the boards and flows of the sessions ticket, without
        // the live turn.
        if std::env::args().nth(1).as_deref() == Some("sessions") {
            for dark in [true, false] {
                sessions::empty_board(context(), &out_dir(), dark);
                sessions::approval_board(context(), &out_dir(), dark);
                closing::ask_board(context(), &out_dir(), dark);
            }
            sessions::states_and_switching(context());
            sessions::answers_from_afar(context());
            sessions::finished_in_the_background(context());
            sessions::reloads_reach_every_agent(context());
            sessions::a_question_left_behind_is_announced(context());
            sessions::a_finished_turn_is_shown_when_the_window_returns(context());
            closing::closing_a_session(context());
            closing::closing_a_workspace(context());
            golden::finish(false);
            return;
        }
        boards();
        theme::roles_agree_in_both_themes(context);
        theme::icons_are_14_px(context());
        theme::auto_follows_the_system(context());
        theme::a_look_reaches_the_window(context());
        theme::a_size_reaches_the_window(context());
        a_reader_who_scrolled_up_stays_there();
        an_unfolded_row_stays_under_the_pointer();
        capture("app-turn-dark", true);
        capture("app-turn-light", false);
        composer::run(context);
        add_menu::run(context);
        files::run(context);
        overlays::run(context);
        settings::run(context, &out_dir());
        context_page::run(context);
        sheets::run(context, &out_dir());
        kept::run(context);
        cards::run(context);
        commands::run(context);
        palette_help::keys(context());
        sessions::states_and_switching(context());
        sessions::answers_from_afar(context());
        sessions::finished_in_the_background(context());
        sessions::reloads_reach_every_agent(context());
        closing::closing_a_session(context());
        closing::closing_a_workspace(context());
        projects::the_acts_reach_the_dialog(context());
        projects::open_project_shows_the_dialog_before_any_chooser(context());
        projects::a_save_reaches_the_file_the_sidebar_and_new_agents(context());
        projects::open_project_writes_a_record_only_when_one_is_asked_for(context());
        projects::the_at_picker_lists_every_folder_of_the_project(context());
        sidebar_flows();
        markdown::the_column_and_the_composer_share_a_measure(context());
        viewer::clicks_open_the_viewer(context());
        trace::the_switch_and_its_key_change_the_view(context());
        trace::a_click_chooses_and_opens_and_the_ground_pans(context());
        trace::reading_a_node(context());
        trace::asides_far_search_and_gone(context());
        trace::one_walk_one_selection(context());
        trace::every_way_in_keeps_one_selection(context());
        trace::a_call_is_one_call_across_turns(context());
        trace::reading_what_was_sent(context());
        trace::the_facts_never_break_a_word(context());
        trace::the_zoom_steps_fits_and_follows(context());
        trace::a_press_on_the_plane_takes_the_keys_from_the_composer(context());
        trace::three_hundred_nodes(context());
        trace::forty_turns_idle(context());
        trace::a_running_turn_after_forty(context());
        rail_flows();
        run_line::the_line_spans_the_column(context());
        run_line::the_red_goes_out_and_the_line_follows_the_front(context());
        run_line::only_the_line_asks_for_frames(context());
        run_line::the_live_mark_is_the_critter_and_each_phase_plays_its_scene(context());
        run_line::the_live_mark_moves_with_the_clock_and_stands_still_without_it(context());
        run_line::the_toggles_answer_while_a_turn_runs(context());
        neurons::the_neurons_move_alone(context());
        neurons::the_neurons_go_with_the_first_message(context());
        neurons::a_held_clock_holds_the_neurons_still(context());
        welcome::the_setup_row_tells_where_the_session_is(context());
        welcome::the_project_chip_is_a_menu_of_the_project(context());
        welcome::the_menus_open_fully_with_the_composer_in_the_middle(context());
        welcome::the_welcome_stays_beside_the_pane(context());
        welcome::choosing_another_workspace_moves_the_empty_session(context());
        welcome::ticking_new_worktree_moves_the_session_into_one_and_back(context());
        welcome::outside_a_repository_the_box_is_disabled(context());
        welcome::a_move_carries_the_images_and_pastes_and_the_caret_goes_to_the_end(context());
        welcome::text_typed_while_the_start_is_pending_goes_along(context());
        welcome::a_session_used_while_the_start_is_pending_is_left_as_it_is(context());
        welcome::one_move_is_on_its_way_at_a_time(context());
        welcome::an_empty_session_with_a_draft_is_not_reused(context());
        welcome::a_start_already_on_its_way_takes_the_carry(context());
        welcome::a_long_workspace_name_is_cut_before_it_pushes_the_box_out(context());
        welcome::the_slash_list_keeps_its_side_while_typed_to(context());
        // The live turn runs once: it chooses the Lulu home, which a process
        // does once, so it is dark only.
        live::turn(context(), out_dir());
        for dark in [true, false] {
            boards::two_thousand_steps(context(), &out_dir(), dark);
        }
        boards::narrow_pane(context());
        golden::finish(true);
    }
}

fn main() {
    // First, as in the app's own `main`: the review pane's commit runs in the
    // OS sandbox, whose launcher is this binary (`docs/design/sandbox.md`).
    lulu_sdk::capabilities::io::sandbox::enter();
    // Built on every Unix, so that a method the boards call is checked on
    // Linux too, and run on macOS alone, where the references are drawn.
    #[cfg(unix)]
    let boards = macos::run;
    #[cfg(not(unix))]
    let boards = || {};
    if cfg!(target_os = "macos") {
        boards();
    } else {
        eprintln!("screenshots: skipped; no headless renderer on this platform");
    }
}
