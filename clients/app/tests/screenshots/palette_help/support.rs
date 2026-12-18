//! The helpers the palette and Help checks share: a catalog, sessions, the keys typed.

use super::*;

/// What the started agent would give: a skill and a few tools.
pub(super) fn catalog() -> Catalog {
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
pub(super) fn sessions() -> Vec<SessionMeta> {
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

pub(super) fn frame(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

pub(super) fn save(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    out: &Path,
    name: &str,
) {
    frame(cx, handle);
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    crate::golden::record(&image, out, name);
}

pub(super) fn press(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
}

pub(super) fn type_text(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, text: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
}

/// The labels of the rows the open palette lists, group by group.
pub(super) fn listed(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
) -> Vec<(PaletteGroup, String)> {
    cx.update(|cx| {
        let palette = session_view
            .read(cx)
            .palette()
            .expect("the palette is open")
            .clone();
        palette
            .read(cx)
            .rows()
            .iter()
            .map(|row| (row.group, row.label.clone()))
            .collect()
    })
}

pub(super) fn composer(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    text: &str,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_composer_text(text, window, cx);
        });
    })
    .unwrap();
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
                    let mut session_view = SessionView::new(
                        None,
                        None,
                        facts,
                        "/Users/you/lulu-coding-agent".into(),
                        window,
                        cx,
                    );
                    session_view.hold_clock_still();
                    session_view.set_sessions(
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
                    session_view
                        .begin_turn("the shell card should say esc skip, not esc leave out", cx);
                    session_view.apply_events(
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
                    session_view.set_all_sessions(sessions(), cx);
                    session_view
                });
                entity = Some(workspace.clone());
                let shell = lulu_app::views::Shell::over(workspace, window, cx);
                cx.new(|cx| Root::new(shell, window, cx))
            },
        )
        .unwrap();
    (handle, entity.unwrap())
}
