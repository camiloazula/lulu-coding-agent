use super::*;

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
    use crate::glyph::tests::{is_test_file, production_lines, rust_files, source_root};
    let panels = source_root().join("panels");
    assert!(!panels.join("chrome").exists());
    let sheet = |path: &std::path::Path| {
        path == panels.join("sheet.rs")
            || path.starts_with(panels.join("sheet"))
            || is_test_file(path.strip_prefix(&panels).unwrap())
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
