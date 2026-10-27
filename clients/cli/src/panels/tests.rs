use super::*;

#[test]
fn paste_into_buffer_appends_and_strips_control_chars() {
    let mut buf = String::from("sk-");
    // A clipboard with a trailing newline and an embedded tab — both must
    // be dropped so a single-line field stays single-line and no literal
    // newline reaches a panel's save handler.
    paste_into_buffer(&mut buf, "abc123\tDEF\n");
    assert_eq!(buf, "sk-abc123DEF");
    // Unicode is preserved; only control chars are filtered.
    let mut u = String::new();
    paste_into_buffer(&mut u, "café\r\n");
    assert_eq!(u, "café");
}

#[test]
fn scroll_offset_keeps_selection_in_view() {
    // Everything fits → no scroll.
    assert_eq!(scroll_offset(5, 8, 4), 0);
    // Degenerate page → no scroll, no panic.
    assert_eq!(scroll_offset(10, 0, 3), 0);

    // 16 items, 8-row window.
    assert_eq!(scroll_offset(16, 8, 0), 0, "top stays at offset 0");
    assert_eq!(scroll_offset(16, 8, 3), 0, "still within the top half");
    assert_eq!(scroll_offset(16, 8, 8), 4, "centered (selected - page/2)");

    // The bug the palette had: the last item must stay on-screen. The
    // offset clamps to total - page, keeping the selected row inside the
    // visible window [offset, offset + page).
    let off = scroll_offset(16, 8, 15);
    assert_eq!(off, 8);
    assert!(15 >= off && 15 < off + 8);
}

#[test]
fn narrow_hint_rows_keep_navigation_and_close_visible() {
    // The model tab has the longest list hint row: five keys.
    let mut cfg = agent::Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    let model = ActivePanel::settings(ModelSheet::with_loaded_models(
        &cfg,
        &[(
            agent::ProviderName::anthropic(),
            vec!["a".into(), "b".into()],
        )],
    ));
    let keymap = model.keymap();
    assert_eq!(keymap.bindings().len(), 5);
    let line = keymap.hint_line(60);
    let text = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert!(text.starts_with("↑↓ move"), "{text}");
    assert!(text.ends_with("esc close"), "{text}");
    assert!(crate::ui_text::line_width(&line) <= 60);

    let tiny = keymap.hint_line(12);
    let tiny_text = tiny
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert_eq!(tiny_text, "esc close");
}

/// One sheet (§12): outside the sheet, no panel reads a key, types into a
/// buffer, places the cursor or scrolls a list; `panels/chrome/` is gone.
#[test]
fn no_panel_keeps_its_own_edit_buffer_or_scroller() {
    use crate::glyph::tests::{production_lines, rust_files, source_root};
    let panels = source_root().join("panels");
    assert!(!panels.join("chrome").exists());
    let sheet = |path: &std::path::Path| {
        path == panels.join("sheet.rs")
            || path == panels.join("sheet/render.rs")
            || path == panels.join("layout.rs")
            || path == panels.join("edit.rs")
            || path == panels.join("render_tests.rs")
            || path.starts_with(panels.join("render_tests"))
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "tests.rs")
    };
    let mut files = Vec::new();
    rust_files(&panels, &mut files);
    assert!(files.iter().any(|path| path.ends_with("panels/model.rs")));
    let mut offenders = Vec::new();
    for path in files.iter().filter(|path| !sheet(path)) {
        let source = std::fs::read_to_string(path).unwrap();
        for (line, code) in production_lines(&source) {
            if [
                "KeyCode::",
                "set_cursor_position",
                "scroll_offset(",
                "paste_into_buffer(",
            ]
            .iter()
            .any(|pattern| code.contains(pattern))
            {
                offenders.push(format!("{}:{line}: {}", path.display(), code.trim()));
            }
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
}
