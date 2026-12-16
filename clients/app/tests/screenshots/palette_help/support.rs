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
