//! Form sheets drawn: an MCP server's form, a model list that comes later, every form on 24 rows.

use super::*;

/// The form mockup: an MCP server's fields, a secret in the environment
/// shown as set, a timeout being edited (underlined, the cursor after it),
/// the delete in `err`, the field's help on the detail line and the field
/// editor's keys.
#[test]
fn an_mcp_servers_form_edits_a_field_in_place() {
    let theme = crate::theme::theme();
    let cfg = Arc::new(model_cfg());
    let mut sheet = mcp_with_server();
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "MCP server github");
    assert!(
        title.starts_with(" MCP server github   saved to ~/.lulu/config.yaml"),
        "{rows:#?}"
    );
    assert!(title.ends_with("esc back"), "{rows:#?}");
    let (_, name) = find_row(&rows, "Name");
    assert!(name.ends_with(" github"), "{rows:#?}");
    let (_, stdio) = find_row(&rows, "stdio");
    assert!(stdio.contains("● stdio"), "{rows:#?}");
    let (_, command) = find_row(&rows, "Command");
    assert!(
        command.ends_with(" npx -y @modelcontextprotocol/server-github"),
        "{rows:#?}"
    );
    let (_, env) = find_row(&rows, "Env  ");
    assert!(env.ends_with(" GITHUB_TOKEN=••••••••"), "{rows:#?}");
    assert!(!rows.join("\n").contains("ghp-secret"));
    let (_, startup) = find_row(&rows, "Startup timeout");
    assert!(startup.ends_with(" 45 seconds"), "{rows:#?}");
    let (_, tool) = find_row(&rows, "Tool timeout");
    assert!(tool.ends_with(" 30 seconds  default"), "{rows:#?}");

    // Editing: the field holds the number only, the unit follows the cursor.
    sheet.sheet_mut().set_focus("startup");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    let (buffer, rows, cursor) = inner(&sheet);
    let (y, startup) = find_row(&rows, "Startup timeout");
    assert!(startup.starts_with("  ›   Startup timeout"), "{rows:#?}");
    assert!(startup.ends_with("timeout     45  seconds"), "{rows:#?}");
    let field = style_on(&buffer, y, "45");
    assert!(field.add_modifier.contains(Modifier::UNDERLINED));
    assert_eq!(style_on(&buffer, y, "seconds").fg, Some(theme.hint));
    let x = u16::try_from(crate::ui_text::display_width(&startup) - "  seconds".len()).unwrap() + 1;
    assert_eq!(cursor, Some(Position::new(x, y)));
    let (y, delete) = find_row(&rows, "Delete this server");
    assert_eq!(delete.trim(), "Delete this server");
    assert_eq!(
        style_on(&buffer, y, "Delete this server").fg,
        Some(theme.err)
    );
    assert_eq!(
        rows[rows.len() - 4],
        " Seconds to wait for the server to start. Leave it empty to use the default, 10."
    );
    assert_eq!(
        rows[rows.len() - 2],
        " enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
}

/// An HTTP server's form: the bearer token is its own row, set as the mask
/// and typed as dots (the token never on screen, the detail line says how it
/// is kept), and the variable is labelled as one.
#[test]
fn an_http_servers_form_draws_the_bearer_token_masked() {
    let mut cfg = model_cfg();
    cfg.capabilities
        .get_mut("mcp")
        .and_then(|entry| entry.configurations.get_mut("servers"))
        .and_then(|servers| servers.get_mut("search"))
        .and_then(|server| server.as_object_mut())
        .expect("the search server")
        .insert("bearer_token".to_string(), "coco_do_not_draw".into());
    let cfg = Arc::new(cfg);
    let mut sheet = McpSheet::new(capability_mcp::McpCapability::shared(), &cfg);
    sheet.sheet_mut().set_focus("server:search");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    sheet.sheet_mut().set_focus("token");
    let (_, rows, _) = inner(&sheet);
    let (_, token) = find_row(&rows, "Bearer token  ");
    assert!(token.ends_with(" ••••••••"), "{rows:#?}");
    find_row(&rows, "Bearer token from env");
    assert!(
        rows.iter().any(|row| row.contains(
            "The token itself, without Bearer. Shows as ••••••••, kept as saved; empty removes it."
        )),
        "{rows:#?}"
    );

    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    for ch in "coco_typed".chars() {
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (_, rows, _) = inner(&sheet);
    let screen = rows.join("\n");
    assert!(!screen.contains("coco_typed"), "{screen}");
    assert!(!screen.contains("coco_do_not_draw"), "{screen}");
    let (_, editing) = find_row(&rows, "Bearer token  ");
    assert!(editing.ends_with("••••••••••"), "{rows:#?}");
}

/// `ctrl+d`-free delete: the form's delete asks on the detail line first,
/// and `esc` keeps the server.
#[test]
fn deleting_a_server_asks_first() {
    let cfg = Arc::new(model_cfg());
    let mut sheet = mcp_with_server();
    sheet.sheet_mut().set_focus("delete");
    let action = press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    assert!(matches!(action, PanelAction::None), "{action:?}");
    let (_, rows, _) = inner(&sheet);
    assert_eq!(
        rows[rows.len() - 4],
        " ⊘ Delete MCP server github?  Delete this server"
    );
    assert_eq!(rows[rows.len() - 2], " enter delete  ·  esc keep");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Esc));
    let (_, rows, _) = inner(&sheet);
    find_row(&rows, "MCP server github");
}

/// `enter` on the question deletes the server: it leaves the global config,
/// MCP reloads, and the sheet is back on the list, without it.
#[test]
fn confirming_the_question_deletes_the_server() {
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let mut cfg = Arc::new(model_cfg());
    let mut global = Arc::clone(&cfg);
    let mut sheet = mcp_with_server();
    sheet.sheet_mut().set_focus("delete");
    let enter = KeyEvent::from(KeyCode::Enter);
    SheetOwner::take_key(&mut sheet, enter, &mut cfg, &mut global, &writer);
    let action = SheetOwner::take_key(&mut sheet, enter, &mut cfg, &mut global, &writer);
    assert!(
        matches!(&action, PanelAction::McpReloadWithMessage(text)
            if text == "Deleted MCP server `github`."),
        "{action:?}"
    );
    let servers = global
        .capabilities
        .get("mcp")
        .and_then(|entry| entry.configurations.get("servers"))
        .and_then(serde_json::Value::as_object)
        .expect("the servers");
    assert!(!servers.contains_key("github"), "{servers:?}");
    assert!(servers.contains_key("search"), "{servers:?}");
    let ids: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert!(!ids.contains(&"server:github"), "{ids:?}");
    assert!(ids.contains(&"server:search"), "{ids:?}");
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "MCP servers");
    assert!(title.ends_with("esc close"), "{rows:#?}");
    assert!(!rows.iter().any(|row| row.contains("github")), "{rows:#?}");
}

/// The model sheet on [`model_cfg`] in an app, its lists still loading.
fn loading_app() -> crate::app::App {
    let cfg = Arc::new(model_cfg());
    let mut app = live_app();
    app.settings.config = Arc::clone(&cfg);
    app.settings.global_config = Arc::clone(&cfg);
    app.panel = ActivePanel::settings(ModelSheet::loading(&cfg));
    app
}

/// The `OpenAI` list comes in on `app`'s open model sheet, as a fetch lands it.
fn models_arrive(app: &crate::app::App) {
    let Some(crate::panels::Page::Model(sheet)) = app.panel.page() else {
        panic!("the model sheet");
    };
    sheet.arrive(
        &agent::ProviderName::openai(),
        &["nemotron-3.5-lightning", "qwen2.5-coder:14b"],
    );
}

/// A model list that comes in after `/model` opens: the next frame draws
/// it, the viewport grows for it, and a key acts on it, each on its own
/// (no other one has read the rows first).
#[test]
fn a_model_list_that_comes_in_later_is_drawn_sized_and_chosen() {
    // Drawn: the frame reads the rows it draws.
    let mut app = loading_app();
    let before = app.panel.height(None);
    let loading = |screen: &[String]| {
        screen
            .iter()
            .filter(|row| row.contains("loading models…"))
            .count()
    };
    let screen = draw_sized(WIDTH, 40, |frame, _| {
        crate::tui::tests::draw(&mut app, frame);
    });
    assert_eq!(loading(&screen), 2, "both providers: {screen:#?}");
    models_arrive(&app);
    let screen = draw_sized(WIDTH, 40, |frame, _| {
        crate::tui::tests::draw(&mut app, frame);
    });
    for text in ["qwen2.5-coder:14b", "Model settings"] {
        assert!(
            screen.iter().any(|row| row.contains(text)),
            "{text}: {screen:#?}"
        );
    }
    assert_eq!(loading(&screen), 1, "Anthropic's list is still loading");
    assert!(app.panel.height(None) > before, "the sheet grew");

    // Sized: the viewport the run loop sizes grows before any frame.
    let mut app = loading_app();
    let loading = live_area_height(&mut app, WIDTH);
    models_arrive(&app);
    let loaded = live_area_height(&mut app, WIDTH);
    assert_eq!(
        loaded - loading,
        app.panel.height(None) - before,
        "grew by the rows"
    );
    assert!(loaded > loading);

    // Chosen: with no frame since, `↓` and `enter` reach the list that came
    // in (under Anthropic's row, still loading) and use its second model.
    let mut app = loading_app();
    models_arrive(&app);
    crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Down));
    crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Down));
    let action = crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(&action, crate::events::key_events::KeyAction::Panel(PanelAction::SwapModel(model))
            if model.to_string() == "openai:qwen2.5-coder:14b"),
        "{action:?}"
    );
}

/// The model in use changes under an open sheet (`/model` typed from a
/// queued message, a reload): the next frame and the next key follow it.
/// Here it moves to Anthropic, so the `Model settings` link moves to that
/// group, and `enter` on it opens the settings of the model now in use.
#[test]
fn the_model_sheet_follows_the_model_in_use_between_frames() {
    let mut app = loading_app();
    app.panel = ActivePanel::settings(model_sheet());
    if let Some(sheet) = app.panel.sheet_mut() {
        sheet.set_focus("settings");
    }
    let screen = draw_sized(WIDTH, 40, |frame, _| {
        crate::tui::tests::draw(&mut app, frame);
    });
    let link = screen
        .iter()
        .find(|row| row.contains("Model settings"))
        .expect("the link");
    assert!(link.contains("nemotron-3.5-lightning ▸"), "{screen:#?}");
    let mut moved = model_cfg();
    moved.model = Some("anthropic:claude-sonnet-4-5".parse().expect("a model"));
    let moved = Arc::new(moved);
    app.settings.config = Arc::clone(&moved);
    app.settings.global_config = moved;

    // The key, with no frame since: the link now names the Anthropic model,
    // and `enter` opens that model's settings, not the old one's.
    let action = crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
    assert!(
        matches!(&action, crate::events::key_events::KeyAction::None),
        "{action:?}"
    );
    let screen = draw_sized(WIDTH, 40, |frame, _| {
        crate::tui::tests::draw(&mut app, frame);
    });
    assert!(
        screen
            .iter()
            .any(|row| row.contains("Settings  ›  Model  ›  claude-sonnet-4-5 settings")),
        "{screen:#?}"
    );
    crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Esc));
    let screen = draw_sized(WIDTH, 40, |frame, _| {
        crate::tui::tests::draw(&mut app, frame);
    });
    let in_use = screen
        .iter()
        .find(|row| row.contains("in use"))
        .expect("the model in use");
    assert!(in_use.contains("● claude-sonnet-4-5"), "{screen:#?}");
    assert!(
        !screen
            .iter()
            .any(|row| row.contains("● nemotron-3.5-lightning")),
        "{screen:#?}"
    );
}

/// An app on a 24-row terminal whose live area is already crowded: a turn
/// running, a queued message and an eight-line draft, so an open form has
/// only a row or two of its list on screen and must scroll.
fn crowded_app(cfg: Config, panel: ActivePanel) -> crate::app::App {
    let mut app = live_app();
    let cfg = Arc::new(cfg);
    app.settings.config = Arc::clone(&cfg);
    app.settings.global_config = cfg;
    app.panel = panel;
    app.start_stream();
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "and the docs".to_string(),
            images: Vec::new(),
        });
    set_input(&mut app, "1\n2\n3\n4\n5\n6\n7\n8");
    app
}

/// `app` drawn on an 80×24 terminal: its rows and where the cursor is.
fn draw_terminal(app: &mut crate::app::App) -> (Vec<String>, Option<Position>) {
    let area = Rect::new(0, 0, 80, 24);
    let mut buffer = Buffer::empty(area);
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::tests::draw(app, &mut frame);
        frame.cursor_position()
    };
    let rows = (0..area.height).map(|y| row_at(&buffer, y)).collect();
    (rows, cursor)
}

/// Every form scrolls on a 24-row terminal: whichever row has the focus is
/// on screen, the list scrolls to show it, and a value being edited holds
/// the cursor at the end of its text, at every scroll offset. The form is in
/// the input box throughout, whose bottom border stays the last row.
#[test]
fn every_form_scrolls_on_a_24_row_terminal_with_the_cursor_in_its_field() {
    type Open = fn() -> (Config, ActivePanel, Vec<KeyEvent>);
    let forms: [(&str, Open); 5] = [
        ("telemetry", || {
            let cfg = model_cfg();
            let panel = ActivePanel::settings(telemetry_sheet(&cfg));
            (cfg, panel, Vec::new())
        }),
        ("mcp stdio server", || {
            let cfg = model_cfg();
            let enter = KeyEvent::from(KeyCode::Enter);
            // The server list opens on its first server, `github`.
            (cfg.clone(), integrations(&cfg, "mcp"), vec![enter, enter])
        }),
        ("mcp http server", || {
            let cfg = model_cfg();
            let enter = KeyEvent::from(KeyCode::Enter);
            let down = KeyEvent::from(KeyCode::Down);
            (
                cfg.clone(),
                integrations(&cfg, "mcp"),
                vec![enter, down, enter],
            )
        }),
        ("model provider", || {
            let cfg = model_cfg();
            let ctrl_e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
            (cfg, ActivePanel::settings(model_sheet()), vec![ctrl_e])
        }),
        ("model settings", || {
            let cfg = model_cfg();
            let mut sheet = model_sheet();
            sheet.sheet_mut().set_focus("settings");
            let enter = KeyEvent::from(KeyCode::Enter);
            (cfg, ActivePanel::settings(sheet), vec![enter])
        }),
    ];
    for (name, open) in forms {
        let (cfg, panel, keys) = open();
        let mut app = crowded_app(cfg, panel);
        for key in keys {
            crate::events::key_events::press_key(&mut app, key);
        }
        let rows: Vec<crate::panels::sheet::Row> = app
            .panel
            .sheet()
            .map(|sheet| sheet.rows().to_vec())
            .unwrap_or_default();
        assert!(rows.len() > 1, "{name}: a form");
        let mut hidden = false;
        for row in rows.iter().filter(|row| row.kind != RowKind::Locked) {
            if let Some(sheet) = app.panel.sheet_mut() {
                sheet.set_focus(&row.id);
            }
            let (screen, _) = draw_terminal(&mut app);
            // The form sits in the input box, in the status line's place:
            // the input's text, the rule, the form, and the box's bottom
            // border, the last row; no status line while it is open.
            assert!(
                screen.iter().any(|line| line.starts_with("│ ❯")),
                "{name}: {screen:#?}"
            );
            assert!(
                screen.iter().any(|line| line.starts_with('├')),
                "{name}: {screen:#?}"
            );
            assert!(
                screen.last().is_some_and(|line| line.starts_with('╰')),
                "{name}: {screen:#?}"
            );
            assert!(
                !screen.iter().any(|line| line.contains("‖ Manual")),
                "{name}: {screen:#?}"
            );
            // The focused row's lead, not a sub-screen's trail.
            let focused = screen
                .iter()
                .find(|line| line.starts_with("│  › "))
                .unwrap_or_else(|| panic!("{name}: {} not shown: {screen:#?}", row.id));
            assert!(focused.contains(&row.label), "{name}: {screen:#?}");
            hidden |= rows
                .iter()
                .any(|other| !screen.iter().any(|line| line.contains(&other.label)));
            if !matches!(row.kind, RowKind::Value { .. }) {
                continue;
            }
            // Edit the value: clear it, type `7`, and find the cursor on
            // the field, just after the `7` (or its mask).
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
            crate::events::key_events::press_key(
                &mut app,
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            );
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Char('7')));
            let (screen, cursor) = draw_terminal(&mut app);
            let cursor = cursor.unwrap_or_else(|| panic!("{name}: no cursor on {}", row.id));
            let line = &screen[usize::from(cursor.y)];
            assert!(
                line.contains(&row.label),
                "{name}: the cursor is on `{line}`, not on {}",
                row.id
            );
            let before: String = line
                .chars()
                .nth(usize::from(cursor.x) - 1)
                .into_iter()
                .collect();
            let typed = if row.secret { "•" } else { "7" };
            assert_eq!(before, typed, "{name}: {} at {cursor:?}: `{line}`", row.id);
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Esc));
        }
        assert!(
            hidden,
            "{name}: the form never had to scroll: too roomy a test"
        );
    }
}
