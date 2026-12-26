//! What the runner runs: every board and flow once, in the suite its selector
//! names (`cargo test -p lulu-app --test screenshots -- <suite>`), and the
//! selectors that are several suites.

use std::collections::BTreeSet;
use std::path::Path;

use gpui_kit::HeadlessAppContext;

use super::{
    add_menu, appearance, boards, cards, closing, commands, composer, context_page, files, kept,
    live, macos, markdown, meter, neurons, overlays, palette_help, pinned, projects, rail,
    run_line, sessions, settings, sheets, sidebar, terminal_tab, theme, trace, viewer, welcome,
    worktrees,
};

/// One board or flow, named by its path (`sidebar::the_panel_toggles`): how
/// `-- list` prints it, how a failure names it, and how a check listed twice
/// is found (function pointers do not compare reliably).
pub(crate) struct Check {
    pub name: &'static str,
    pub run: Run,
}

/// How a check is run.
pub(crate) enum Run {
    /// A board, drawn in dark and in light and compared with its reference.
    Board(fn(HeadlessAppContext, &Path, bool)),
    /// Several boards, each on a window of its own.
    Boards(fn(fn() -> HeadlessAppContext, &Path, bool)),
    /// A flow: it asserts, and compares no picture with a reference (some,
    /// `settings::run` and `live::turn`, write stills for review).
    Flow(fn(HeadlessAppContext)),
    /// Several flows, each on a window of its own.
    Flows(fn(fn() -> HeadlessAppContext)),
}

/// What one selector runs.
pub(crate) struct Suite {
    pub name: &'static str,
    pub about: &'static str,
    pub checks: &'static [Check],
}

/// `check!(Board sidebar::design_board)`: the check of that path, named by it.
macro_rules! check {
    ($run:ident $path:path) => {
        Check {
            name: stringify!($path),
            run: Run::$run($path),
        }
    };
}

/// Every suite, in the order the whole run takes them: every suite's boards
/// first, dark then light, then every suite's flows. So the live turn, which
/// writes the Lulu home's config, comes after every board (the 2,000-step one
/// of `long` too) and before one flow only, `long`'s narrow pane.
pub(crate) static SUITES: &[Suite] = &[
    Suite {
        name: "theme",
        about: "the themes' roles in both modes, the icons, and what a look reaches",
        checks: &[
            check!(Flows theme::roles_agree_in_both_themes),
            check!(Flow theme::icons_are_14_px),
            check!(Flow theme::auto_follows_the_system),
            check!(Flow theme::a_look_reaches_the_window),
            check!(Flow theme::a_size_reaches_the_window),
        ],
    },
    Suite {
        name: "scroll",
        about: "where the transcript keeps the reader",
        checks: &[
            check!(Flow macos::a_reader_who_scrolled_up_stays_there),
            check!(Flow macos::an_unfolded_row_stays_under_the_pointer),
        ],
    },
    Suite {
        name: "turn",
        about: "a turn's boards: working, done, its pane and the scripted capture",
        checks: &[
            check!(Board macos::capture),
            check!(Board boards::working),
            check!(Board boards::working_pane),
            check!(Board boards::done_board),
            check!(Board boards::done_board_inline),
            check!(Board boards::done_board_large),
            check!(Board boards::done_pane),
            check!(Flow boards::an_image_shows_after_resume),
        ],
    },
    Suite {
        name: "readme",
        about: "the README's picture (written, not compared)",
        checks: &[check!(Board boards::readme_board)],
    },
    Suite {
        name: "empty",
        about: "the empty session's board",
        checks: &[check!(Board sessions::empty_board)],
    },
    Suite {
        name: "job",
        about: "the two boards of a `wait` on a background job",
        checks: &[
            check!(Board boards::job_wait),
            check!(Board boards::job_wait_pane),
        ],
    },
    Suite {
        name: "terminal",
        about: "the Terminal tab's board",
        checks: &[check!(Board terminal_tab::board)],
    },
    Suite {
        name: "switchers",
        about: "the tray's provider, model and effort menus, and a long model id",
        checks: &[
            check!(Board composer::model_popover),
            check!(Board composer::provider_popover),
            check!(Board composer::effort_popover),
            check!(Board composer::long_model_board),
            check!(Flows composer::run),
            check!(Flows overlays::run),
        ],
    },
    Suite {
        name: "composer",
        about: "the composer with its attachments",
        checks: &[check!(Board composer::attachments)],
    },
    Suite {
        name: "add",
        about: "the composer's `+`, its Add menu and its submenus",
        checks: &[check!(Board add_menu::board), check!(Flows add_menu::run)],
    },
    Suite {
        name: "add-plugins",
        about: "the Add menu's plugins and skills: the config written, Settings opened",
        checks: &[check!(Flow sheets::the_add_menus_plugins_reach_the_file_and_settings)],
    },
    Suite {
        name: "files",
        about: "the `@` file picker's board and flows",
        checks: &[check!(Board files::board), check!(Flows files::run)],
    },
    Suite {
        name: "settings",
        about: "the Settings sheet's pages but Appearance, Context, Plugins and Skills",
        checks: &[
            check!(Board settings::providers),
            check!(Board settings::defaults),
            check!(Board settings::editor),
            check!(Board settings::security_boards),
            check!(Board settings::security_sandbox_off_board),
            check!(Flows settings::run),
        ],
    },
    Suite {
        name: "appearance",
        about: "Settings › Appearance",
        checks: &[
            check!(Boards appearance::boards),
            check!(Flows appearance::run),
        ],
    },
    Suite {
        name: "context",
        about: "Settings › Context and the meter card's way to it",
        checks: &[
            check!(Board context_page::board),
            check!(Board context_page::crowded),
            check!(Flows context_page::run),
        ],
    },
    Suite {
        name: "plugins",
        about: "Settings › Plugins, and the sheets' keys and closing",
        checks: &[
            check!(Board sheets::plugins_board),
            check!(Board sheets::plugins_empty_board),
            check!(Board sheets::plugins_keys_board),
            check!(Board sheets::plugins_plan_board),
            check!(Flows sheets::run),
        ],
    },
    Suite {
        name: "skills",
        about: "Settings › Skills and its folders",
        checks: &[
            check!(Board sheets::skills_board),
            check!(Board sheets::skills_crowded_board),
            check!(Flows sheets::skills_run),
        ],
    },
    Suite {
        name: "kept",
        about: "what the app keeps between launches",
        checks: &[check!(Flows kept::run)],
    },
    Suite {
        name: "cards",
        about: "the question, shell and aside cards and the esc ladder",
        checks: &[
            check!(Board cards::approval_board),
            check!(Board cards::approval_risky_card),
            check!(Board cards::states_board),
            check!(Flows cards::run),
        ],
    },
    Suite {
        name: "trace-keys",
        about: "the Trace plane's keys beside a question card",
        checks: &[check!(Flow cards::the_trace_plane_hears_esc_and_leaves_the_question_its_keys)],
    },
    Suite {
        name: "commands",
        about: "`/status`, `/clear`, `/copy` and `/skills`",
        checks: &[check!(Flows commands::run)],
    },
    Suite {
        name: "palette",
        about: "the palette, Help and the window's keys",
        checks: &[
            check!(Board palette_help::palette),
            check!(Board palette_help::help),
            check!(Flow palette_help::keys),
        ],
    },
    Suite {
        name: "meter",
        about: "the context meter's card, its ring and its bar",
        checks: &[
            check!(Board meter::board),
            check!(Flow meter::closing_and_command),
        ],
    },
    Suite {
        name: "sessions",
        about: "the sessions ticket's boards and flows, without the live turn",
        checks: &[
            check!(Board sessions::approval_board),
            check!(Board closing::ask_board),
            check!(Flow sessions::states_and_switching),
            check!(Flow sessions::answers_from_afar),
            check!(Flow sessions::finished_in_the_background),
            check!(Flow sessions::reloads_reach_every_agent),
            check!(Flow sessions::a_question_left_behind_is_announced),
            check!(Flow sessions::a_finished_turn_is_shown_when_the_window_returns),
            check!(Flow closing::closing_a_session),
            check!(Flow closing::closing_a_workspace),
        ],
    },
    Suite {
        name: "projects",
        about: "the project dialog, Open project, and `@` across a project's folders",
        checks: &[
            check!(Board projects::dialog_board),
            check!(Board projects::open_board),
            check!(Flow projects::the_acts_reach_the_dialog),
            check!(Flow projects::open_project_shows_the_dialog_before_any_chooser),
            check!(Flow projects::a_save_reaches_the_file_the_sidebar_and_new_agents),
            check!(Flow projects::open_project_writes_a_record_only_when_one_is_asked_for),
            check!(Flow projects::the_at_picker_lists_every_folder_of_the_project),
        ],
    },
    Suite {
        name: "sidebar",
        about: "the sidebar's boards and flows but those of the six suites of `-- sidebar`",
        checks: &[
            check!(Board sidebar::design_board),
            check!(Board sidebar::floating_board),
            check!(Board sidebar::arranging_and_searching),
            check!(Board sidebar::workspace_board),
            check!(Board sidebar::strip_board),
            check!(Flow sidebar::the_sidebar_floats_in_a_narrow_window),
            check!(Flow sidebar::the_light_sweeps_a_running_title),
            check!(Flow sidebar::the_slot_holds_a_needs_you_icon_else_the_git_icon),
            check!(Flow sidebar::a_worktree_that_comes_into_the_list_is_a_folder_to_read),
            check!(Flow sidebar::one_reading_of_the_lists_is_one_listing_whatever_the_folders),
            check!(Flow sidebar::a_session_through_a_link_is_read_in_the_workspaces_folder),
            check!(Flow sidebar::a_long_running_title_is_cut_with_the_light_on_it),
            check!(Flow sidebar::the_centre_column_has_the_sidebars_width),
            check!(Flow sidebar::the_sidebar_edge_drags),
            check!(Flow sidebar::the_panel_toggles),
            check!(Flow sidebar::a_top_row_moves_the_window_only_while_held),
            check!(Flow sidebar::the_strip_is_the_windows_handle),
            check!(Flow sidebar::the_strip_says_where_you_are),
            check!(Flow sidebar::the_workspace_header_swaps_its_branch_for_a_menu),
            check!(Flow sidebar::a_workspace_collapses_to_its_header),
            check!(Flow sidebar::the_list_shows_the_newest_six_and_the_rest_on_request),
            check!(Flow sidebar::an_open_menu_stays_in_the_window_when_the_text_grows),
            check!(Flow sidebar::needs_you_mirrors_what_waits_and_is_gone_when_nothing_does),
            check!(Flow sidebar::needs_you_lists_a_session_the_fold_hides),
            check!(Flow sidebar::a_click_moves_no_row_and_a_turn_puts_a_session_on_top),
            check!(Flow sidebar::collapsed_workspaces_keep_their_spacing_in_a_crowded_list),
            check!(Flow sidebar::the_collapse_survives_a_relaunch),
        ],
    },
    Suite {
        name: "archive",
        about: "the Archived board and the archive flows",
        checks: &[
            check!(Board sidebar::archived_board),
            check!(Flow sidebar::archiving_from_the_menu_and_the_key),
            check!(Flow sidebar::archive_all_done_asks_once),
            check!(Flow sidebar::archive_all_done_reaches_past_the_sidebars_fifty),
            check!(Flow sidebar::restoring_from_the_archived_view),
            check!(Flow sidebar::search_finds_an_archived_session_and_opening_it_restores_it),
        ],
    },
    Suite {
        name: "time",
        about: "the By time board, the grouping kept between launches and `ctrl-tab`",
        checks: &[
            check!(Board sidebar::time_board),
            check!(Flow sidebar::switching_to_by_time_and_back),
            check!(Flow sidebar::a_crowded_by_time_list_keeps_its_rows_tall),
            check!(Flow sidebar::plus_on_the_search_row_starts_a_session_in_the_workspace_in_front),
            check!(Flow sidebar::ctrl_tab_cycles_the_recent_sessions_across_workspaces),
            check!(Flow sidebar::back_and_forward_walk_the_sessions_that_were_in_front),
            check!(Flow sidebar::the_grouping_survives_a_relaunch),
        ],
    },
    Suite {
        name: "pinned",
        about: "the Pinned board and the pin's flows",
        checks: &[
            check!(Board pinned::pinned_board),
            check!(Flow pinned::a_pinned_session_moves_to_pinned_and_collapses),
            check!(Flow pinned::pinning_from_the_menu_and_the_palette),
            check!(Flow pinned::the_pinned_collapse_survives_a_relaunch),
        ],
    },
    Suite {
        name: "selection",
        about: "the Selection board and what is done to a selection",
        checks: &[
            check!(Board sidebar::selection_board),
            check!(Flow sidebar::selecting_rows_with_the_pointer_and_the_keyboard),
            check!(Flow sidebar::a_mirrored_row_is_selected_with_its_session),
            check!(Flow sidebar::ranges_run_over_the_rows_as_drawn_and_replace_each_other),
            check!(Flow sidebar::archiving_the_selection_leaves_a_session_in_use),
            check!(Flow sidebar::closing_the_selection_leaves_a_session_in_use),
            check!(Flow sidebar::deleting_the_selection_asks_once),
            check!(Flow sidebar::selecting_in_the_archived_view),
        ],
    },
    Suite {
        name: "worktree",
        about: "a session in a worktree",
        checks: &[
            check!(Flow worktrees::a_worktree_session_is_listed_under_its_workspace),
            check!(Flow worktrees::alt_cmd_n_starts_a_session_in_its_own_worktree),
            check!(Flow worktrees::outside_a_repository_the_ask_is_refused),
            check!(Flow worktrees::leaving_a_worktree_asks_only_when_files_are_uncommitted),
            check!(Flow worktrees::a_worktree_another_session_is_in_is_never_removed),
            check!(Flow worktrees::archive_all_done_removes_the_clean_worktrees_and_counts_the_rest),
            check!(Flow worktrees::the_selection_leaves_the_worktrees_as_archive_all_done_does),
            check!(Flow worktrees::closing_a_session_that_saved_nothing_removes_its_worktree),
            check!(Flow worktrees::opening_a_saved_session_in_a_worktree),
        ],
    },
    Suite {
        name: "rows",
        about: "a session's row on real memory: its keys, rename, delete and words",
        checks: &[
            check!(Flow sidebar::renaming_from_the_keyboard),
            check!(Flow sidebar::renaming_and_deleting),
            check!(Flow sidebar::deleting_the_only_open_session_leaves_an_empty_one),
            check!(Flow sidebar::the_rows_say_when_the_sessions_were_saved_and_no_heading_is_drawn),
            check!(Flow sidebar::an_open_session_not_in_the_list_yet_can_be_renamed),
        ],
    },
    Suite {
        name: "markdown",
        about: "the Markdown board and the column's measure",
        checks: &[
            check!(Board markdown::board),
            check!(Flow markdown::the_column_and_the_composer_share_a_measure),
        ],
    },
    Suite {
        name: "viewer",
        about: "the File viewer board and its clicks",
        checks: &[
            check!(Board viewer::board),
            check!(Flow viewer::clicks_open_the_viewer),
        ],
    },
    Suite {
        name: "trace",
        about: "the Trace view's boards and flows but the walk's and the cost's",
        checks: &[
            check!(Boards trace::boards),
            check!(Flow trace::the_switch_and_its_key_change_the_view),
            check!(Flow trace::a_click_chooses_and_opens_and_the_ground_pans),
            check!(Flow trace::reading_a_node),
            check!(Flow trace::asides_far_search_and_gone),
            check!(Flow trace::the_zoom_steps_fits_and_follows),
            check!(Flow trace::a_press_on_the_plane_takes_the_keys_from_the_composer),
        ],
    },
    Suite {
        name: "walk",
        about: "the Trace view's walk and its one selection",
        checks: &[
            check!(Flow trace::one_walk_one_selection),
            check!(Flow trace::every_way_in_keeps_one_selection),
            check!(Flow trace::a_call_is_one_call_across_turns),
            check!(Flow trace::reading_what_was_sent),
            check!(Flow trace::the_facts_never_break_a_word),
        ],
    },
    Suite {
        name: "trace-cost",
        about: "what a frame of the Trace plane costs",
        checks: &[
            check!(Flow trace::three_hundred_nodes),
            check!(Flow trace::forty_turns_idle),
            check!(Flow trace::a_running_turn_after_forty),
        ],
    },
    Suite {
        name: "rail",
        about: "the turn rail's and the timeline's boards and flows",
        checks: &[
            check!(Boards rail::boards),
            check!(Flow rail::it_comes_with_a_second_turn_and_stays_put),
            check!(Flow rail::a_press_goes_to_its_turn_and_a_drag_scrubs),
            check!(Flow rail::it_keeps_clear_of_the_edges_and_the_controls),
            check!(Flow rail::hover_shows_the_caption_and_leaving_hides_it),
            check!(Flow rail::the_ticks_say_how_each_turn_stands),
            check!(Flow rail::the_timeline_moves_the_plane),
            check!(Flow rail::the_timeline_marks_a_span),
            check!(Flow rail::hover_goes_when_the_rail_is_put_away),
        ],
    },
    Suite {
        name: "line",
        about: "the running line's boards, where it lies and what it costs",
        checks: &[
            check!(Board run_line::running_board),
            check!(Board run_line::waiting_board),
            check!(Board run_line::failed_board),
            check!(Flow run_line::the_line_spans_the_column),
            check!(Flow run_line::the_red_goes_out_and_the_line_follows_the_front),
            check!(Flow run_line::only_the_line_asks_for_frames),
            check!(Flow run_line::the_live_mark_is_the_critter_and_each_phase_plays_its_scene),
            check!(Flow run_line::the_live_mark_moves_with_the_clock_and_stands_still_without_it),
            check!(Flow run_line::the_toggles_answer_while_a_turn_runs),
        ],
    },
    Suite {
        name: "neurons",
        about: "the field under an empty session and what it costs",
        checks: &[
            check!(Flow neurons::the_neurons_move_alone),
            check!(Flow neurons::the_neurons_go_with_the_first_message),
            check!(Flow neurons::a_held_clock_holds_the_neurons_still),
        ],
    },
    Suite {
        name: "welcome",
        about: "the welcome's boards and flows",
        checks: &[
            check!(Board welcome::workspace_menu_board),
            check!(Flow welcome::the_setup_row_tells_where_the_session_is),
            check!(Flow welcome::the_project_chip_is_a_menu_of_the_project),
            check!(Flow welcome::the_menus_open_fully_with_the_composer_in_the_middle),
            check!(Flow welcome::the_welcome_stays_beside_the_pane),
            check!(Flow welcome::choosing_another_workspace_moves_the_empty_session),
            check!(Flow welcome::ticking_new_worktree_moves_the_session_into_one_and_back),
            check!(Flow welcome::outside_a_repository_the_box_is_disabled),
            check!(Flow welcome::a_move_carries_the_images_and_pastes_and_the_caret_goes_to_the_end),
            check!(Flow welcome::text_typed_while_the_start_is_pending_goes_along),
            check!(Flow welcome::a_session_used_while_the_start_is_pending_is_left_as_it_is),
            check!(Flow welcome::one_move_is_on_its_way_at_a_time),
            check!(Flow welcome::an_empty_session_with_a_draft_is_not_reused),
            check!(Flow welcome::a_start_already_on_its_way_takes_the_carry),
            check!(Flow welcome::a_long_workspace_name_is_cut_before_it_pushes_the_box_out),
            check!(Flow welcome::the_slash_list_keeps_its_side_while_typed_to),
        ],
    },
    Suite {
        name: "live",
        about: "a turn through a real agent on a fake server, and what follows it",
        checks: &[check!(Flow live::turn)],
    },
    Suite {
        name: "long",
        about: "the 2,000-step board (its numbers on stderr, not compared), a narrow pane",
        checks: &[
            check!(Board boards::two_thousand_steps),
            check!(Flow boards::narrow_pane),
        ],
    },
];

/// A selector that is several suites: `-- sidebar` is its own and the six
/// that are parts of it; a suite a selector ran with its own keeps running
/// under that selector.
pub(crate) static GROUPS: &[(&str, &[&str])] = &[
    (
        "sidebar",
        &[
            "sidebar",
            "archive",
            "time",
            "pinned",
            "selection",
            "worktree",
            "rows",
        ],
    ),
    (
        "settings",
        &[
            "settings",
            "appearance",
            "context",
            "plugins",
            "skills",
            "add-plugins",
        ],
    ),
    ("trace", &["trace", "walk", "trace-cost", "trace-keys"]),
    ("cards", &["cards", "trace-keys"]),
    ("add", &["add", "add-plugins"]),
    ("sessions", &["sessions", "empty"]),
    ("neurons", &["neurons", "empty"]),
    ("welcome", &["welcome", "empty"]),
];

fn suite(name: &str) -> Option<&'static Suite> {
    SUITES.iter().find(|suite| suite.name == name)
}

/// The suites `selector` names: a group's, or the one suite of that name.
pub(crate) fn chosen(selector: &str) -> Vec<&'static Suite> {
    if let Some((_, names)) = GROUPS.iter().find(|(group, _)| *group == selector) {
        return names.iter().filter_map(|name| suite(name)).collect();
    }
    let found = suite(selector);
    assert!(
        found.is_some(),
        "no suite or group is named `{selector}`; `-- list` names them"
    );
    found.into_iter().collect()
}

/// `-- list`: every suite with its checks, then the groups.
pub(crate) fn list() {
    for suite in SUITES {
        eprintln!("{}: {}", suite.name, suite.about);
        for check in suite.checks {
            let kind = match check.run {
                Run::Board(_) => "board",
                Run::Boards(_) => "boards",
                Run::Flow(_) => "flow",
                Run::Flows(_) => "flows",
            };
            eprintln!("    {kind:6} {}", check.name);
        }
    }
    for (group, names) in GROUPS {
        eprintln!("{group}: {}", names.join(", "));
    }
}

/// No check is in two suites, or twice in one, and no two suites share a name.
pub(crate) fn no_check_is_listed_twice() {
    let mut checks = BTreeSet::new();
    let mut suites = BTreeSet::new();
    for suite in SUITES {
        assert!(suites.insert(suite.name), "two suites are `{}`", suite.name);
        for check in suite.checks {
            assert!(
                checks.insert(check.name),
                "`{}` is listed twice",
                check.name
            );
        }
    }
}

/// A group names suites, each once, and a group named as a suite holds it.
pub(crate) fn every_group_names_suites() {
    let mut groups = BTreeSet::new();
    for (group, names) in GROUPS {
        assert!(groups.insert(*group), "two groups are `{group}`");
        let mut seen = BTreeSet::new();
        for name in *names {
            assert!(suite(name).is_some(), "`{group}` names `{name}`, no suite");
            assert!(seen.insert(*name), "`{group}` names `{name}` twice");
        }
        assert!(
            suite(group).is_none() || names.contains(group),
            "the group `{group}` leaves out its own suite"
        );
    }
}
