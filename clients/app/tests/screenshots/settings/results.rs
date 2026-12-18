//! The search's results: the scroll to a row, the marked row, and the index against the pages.

use lulu_app::views::settings::index;
use lulu_app::views::settings::kit::DrawnPart;

use super::*;

/// The page scrolls to the row a search took the sheet to in the frame after
/// the one that laid it out; a sheet taken to another section in between keeps
/// that page at its top.
pub(crate) fn the_scroll_to_a_row_is_dropped_when_the_sheet_has_moved_on(
    mut cx: HeadlessAppContext,
) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, saver) = with_sample_registry(&whole_config(), dir.path());
    let registry = sheet_backend
        .integrations
        .as_ref()
        .unwrap()
        .registry
        .clone();
    // The last capability, at the foot of the longest page.
    let last = agent::capability_rows::build_rows(&saver.config(), &registry).len() - 1;
    let (handle, settings) = open_settings(
        &mut cx,
        sheet_backend,
        Show::section(NavSection::Capabilities),
    );
    frame(&mut cx, handle);
    let land = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            settings.update(cx, |settings, cx| {
                settings.show(
                    &Show {
                        section: Some(NavSection::Capabilities),
                        place: settings::SettingsTarget::Row(settings::PageRow {
                            id: ("capability", last).into(),
                            field: None,
                            needs: settings::Needs::Nothing,
                        }),
                    },
                    window,
                    cx,
                );
            });
        })
        .unwrap();
        frame(cx, handle);
    };
    // The row is far down: arriving scrolls the page.
    land(&mut cx);
    arrive(&mut cx, handle);
    assert!(cx.update(|cx| settings.read(cx).scrolled()) > px(0.));

    // From the top of the page again, moved on to another page between the
    // two frames: that page stays at its top.
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| {
            settings.show(&Show::section(NavSection::Logs), window, cx);
        });
    })
    .unwrap();
    frame(&mut cx, handle);
    land(&mut cx);
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| {
            settings.show(&Show::section(NavSection::Logs), window, cx);
        });
    })
    .unwrap();
    arrive(&mut cx, handle);
    cx.update(|cx| {
        assert_eq!(settings.read(cx).section(), NavSection::Logs);
        assert_eq!(settings.read(cx).scrolled(), px(0.));
    });
}

/// A row the page being drawn does not draw is not marked, though the search
/// aimed at it and an earlier frame drew it: the provider it was found in
/// changes protocol (outside the window) with the row still aimed at.
pub(crate) fn a_row_the_page_no_longer_draws_is_not_marked(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (sheet_backend, saver) = backend(&board_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, sheet_backend, Show::provider(name("Groq")));
    frame(&mut cx, handle);
    go_to(
        &mut cx,
        handle,
        &settings,
        "strict",
        NavSection::Providers,
        "Strict tool calls",
    );
    assert!(cx.update(|cx| settings.read(cx).marked()));
    assert_eq!(value_of(&mut cx, &settings, "p.name"), "Groq");
    saver.with_docs(|cfg, global, _| {
        for config in [cfg, global] {
            Arc::make_mut(config)
                .providers
                .get_mut(&name("Groq"))
                .expect("Groq is configured")
                .protocol = Some(BackendProtocol::Anthropic);
        }
    });
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |_, cx| cx.notify());
        window.refresh();
    })
    .unwrap();
    frame(&mut cx, handle);
    assert!(
        !cx.update(|cx| settings.read(cx).marked()),
        "its form draws no Strict tool calls now"
    );
}

/// `↑ ↓` over the results scroll the list to the marked row, down and back
/// up, as the file dialog's list follows its focus (§9.14).
pub(crate) fn the_results_list_follows_the_marked_row(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = with_registry(&whole_config(), dir.path());
    let (handle, settings) = open_settings(&mut cx, backend, Show::section(NavSection::Providers));
    cx.update_window(handle.into(), |_, window, cx| {
        settings.update(cx, |settings, cx| settings.set_search("e", window, cx));
    })
    .unwrap();
    frame(&mut cx, handle);
    let rows = cx.update(|cx| settings.read(cx).found()).len();
    assert!(rows > 40, "`e` finds a list taller than the sheet: {rows}");
    let visible = |cx: &mut HeadlessAppContext, at: usize| {
        cx.update_window(handle.into(), |_, window, _| {
            let list = window.find("settings-section-list").bounds();
            let row = window.find(("settings-found", at)).bounds();
            list.top() <= row.top() && row.bottom() <= list.bottom()
        })
        .unwrap()
    };
    assert!(visible(&mut cx, 0));
    assert!(!visible(&mut cx, 30), "row 30 is below the fold");
    for _ in 0..30 {
        press(&mut cx, handle, "down");
    }
    frame(&mut cx, handle);
    cx.update(|cx| assert_eq!(settings.read(cx).found_at(), 30));
    assert!(visible(&mut cx, 30), "the marked row scrolled into view");
    assert!(!visible(&mut cx, 0), "the list moved");
    for _ in 0..30 {
        press(&mut cx, handle, "up");
    }
    frame(&mut cx, handle);
    assert!(visible(&mut cx, 0), "and back up to the first row");
}

/// The family of a choice list's id: `permission` for `("permission", 2)`.
fn family(id: &gpui_kit::ElementId) -> Option<String> {
    match id {
        gpui_kit::ElementId::Name(name) | gpui_kit::ElementId::NamedInteger(name, _) => {
            Some(name.to_string())
        }
        _ => None,
    }
}

/// The index and the pages are kept in step (`settings::index`): every page is
/// drawn, with a config that shows it whole, and what it drew is compared with
/// the index. Whatever a page draws that the search can take you to (a row or a
/// field, a heading, a list of choices) must be in the index, a row or field
/// under the label it shows; every row the index names must be drawn, and a
/// row with a text box must have that box. What is left out on purpose is
/// named here, with why.
pub(crate) fn the_index_and_the_pages_agree(mut cx: HeadlessAppContext) {
    use lulu_app::views::settings::index::{self, SettingsTarget};

    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = with_sample_registry(&whole_config(), dir.path());
    saver.with_docs(|cfg, global, writer| {
        agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::STDIO);
        agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::HTTP);
    });
    let registry = backend.integrations.as_ref().unwrap().registry.clone();
    let all = index::settings(
        index::IndexSources {
            cfg: &saver.config(),
            global_cfg: &saver.global(),
            registry: Some(&registry),
            // What the page reads with no session in front: lulu's global
            // folder and the configured profile's.
            skills: &settings::skills::FoundSkills::read(
                &saver.config(),
                settings::skills::SkillsAt {
                    profile: saver.config().profile(),
                    folders: Vec::new(),
                },
            ),
            plugins: &settings::plugins::FoundPlugins::read(
                &saver.config(),
                settings::skills::SkillsAt {
                    profile: saver.config().profile(),
                    folders: Vec::new(),
                },
            ),
            home: "~/.lulu",
        },
        // No session in front: the Context page draws no session's rows.
        index::FrontSession::default(),
    );
    let (handle, settings) = open_settings(&mut cx, backend, Show::default());
    for section in NavSection::ALL {
        let rows: Vec<_> = all
            .iter()
            .filter(|setting| setting.section == section)
            .filter_map(|setting| match &setting.show.place {
                SettingsTarget::Row(spot) => Some((setting, spot)),
                _ => None,
            })
            .collect();
        let shows = shows_of(section, &rows, &saver.global());
        let drawn = drawn_by(&mut cx, handle, &settings, shows);
        // Web search lists the installed search plugins; with none (as here)
        // it draws only the note that says so.
        assert!(
            !drawn.is_empty() || section == NavSection::WebSearch,
            "{section:?} drew nothing"
        );
        assert_drawn_is_indexed(section, &drawn, &rows);
        assert_index_is_drawn(&mut cx, &settings, section, &drawn, &rows);
    }
}

/// The ways to show `section` that draw every row the index names for it,
/// what each form needs to show every field: an OpenAI-protocol provider has
/// the strict switch; each server of `global_cfg` (the two transports differ); a
/// capability's settings are open under it one at a time.
fn shows_of(
    section: NavSection,
    rows: &[(&index::Setting, &index::PageRow)],
    global_cfg: &Config,
) -> Vec<Show> {
    use lulu_app::views::settings::index::SettingsTarget;
    let mut shows = vec![Show::section(section)];
    match section {
        NavSection::Providers => shows = vec![Show::provider(name("openai"))],
        NavSection::Mcp => {
            shows = agent::mcp_config::server_ids(global_cfg)
                .into_iter()
                .map(|id| Show {
                    section: Some(section),
                    place: SettingsTarget::Server(id),
                })
                .collect();
        }
        NavSection::Capabilities => {
            shows.extend(
                rows.iter()
                    .filter(|(_, spot)| matches!(spot.needs, index::Needs::Expanded(_)))
                    .map(|(setting, _)| Show {
                        section: Some(section),
                        place: setting.show.place.clone(),
                    }),
            );
        }
        _ => {}
    }
    shows
}

/// Show `section` each way of `shows` and record what the frame after
/// each draws.
fn drawn_by(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    shows: Vec<Show>,
) -> Vec<DrawnPart> {
    use lulu_app::views::settings::kit;
    let mut drawn = Vec::new();
    for show in shows {
        cx.update_window(handle.into(), |_, window, cx| {
            settings.update(cx, |settings, cx| settings.show(&show, window, cx));
        })
        .unwrap();
        frame(cx, handle);
        drawn.extend(kit::recording(|| frame(cx, handle)).1);
    }
    drawn
}

/// Everything drawn that a search can take you to is in the index.
fn assert_drawn_is_indexed(
    section: NavSection,
    drawn: &[DrawnPart],
    rows: &[(&index::Setting, &index::PageRow)],
) {
    use agent::capabilities_core::CapabilityGroup;
    use lulu_app::views::settings::kit::PagePart;

    // Choice lists the index holds no row of their own for: the Protocol and
    // Engine lists are the open menus of the fields the index names.
    const NOT_INDEXED_CHOICES: [&str; 2] = ["protocol-choice", "engine-choice"];

    for part in drawn {
        let named = |setting: &index::Setting, spot: &index::PageRow| {
            spot.id == part.id && setting.name == part.label
        };
        let covered = match part.part {
            PagePart::Row | PagePart::Field => {
                rows.iter().any(|(setting, spot)| named(setting, spot))
            }
            PagePart::Heading => {
                rows.iter().any(|(_, spot)| spot.id == part.id)
                    // Capabilities names its groups: sorting, not settings.
                    || CapabilityGroup::ALL
                        .iter()
                        .any(|group| group.as_str().eq_ignore_ascii_case(&part.label))
            }
            PagePart::Choice => {
                let list = family(&part.id);
                list.as_ref().is_some_and(|list| {
                    NOT_INDEXED_CHOICES.contains(&list.as_str())
                        || rows
                            .iter()
                            .any(|(_, spot)| family(&spot.id).as_ref() == Some(list))
                })
            }
        };
        assert!(
            covered,
            "{section:?} draws {:?} ({}, {:?}) that the index does not name",
            part.id, part.label, part.part
        );
    }
}

/// Every row the index names for this page is drawn, under the label the
/// index gives it where it is a row, a field or a heading (the first
/// row of a list of choices is named for the list, not by its label).
fn assert_index_is_drawn(
    cx: &mut HeadlessAppContext,
    settings: &Entity<SettingsSheet>,
    section: NavSection,
    drawn: &[DrawnPart],
    rows: &[(&index::Setting, &index::PageRow)],
) {
    use lulu_app::views::settings::kit::PagePart;
    for (setting, spot) in rows {
        let here: Vec<_> = drawn.iter().filter(|part| part.id == spot.id).collect();
        assert!(
            !here.is_empty(),
            "{section:?}: the index names {:?} ({}), which no page draws",
            spot.id,
            setting.name
        );
        assert!(
            here.iter()
                .any(|part| part.part == PagePart::Choice || part.label == setting.name),
            "{section:?}: {:?} is drawn under {:?}, not {}",
            spot.id,
            here.iter().map(|part| &part.label).collect::<Vec<_>>(),
            setting.name
        );
        if let Some(key) = &spot.field {
            assert!(
                cx.update(|cx| settings.read(cx).input_of(key)).is_some(),
                "{section:?}: {:?} names the text box {key}, which is not drawn",
                spot.id
            );
        }
    }
}
