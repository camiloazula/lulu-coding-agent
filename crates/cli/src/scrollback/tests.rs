use super::*;

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn user_bar_trailing_blank_separates_consecutive_local_commands() {
    let first = TurnBlock::UserBar {
        text: "/capabilities".to_string(),
    };
    let second = TurnBlock::UserBar {
        text: "! true".to_string(),
    };
    let mut combined = Vec::new();
    let mut last_blank = true;
    let mut last_kind = None;

    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        first.kind(),
        vec![Line::raw("/capabilities")],
        block_needs_trailing_blank(&first),
    );
    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        second.kind(),
        vec![Line::raw("! true")],
        block_needs_trailing_blank(&second),
    );

    assert_eq!(combined.len(), 4);
    assert_eq!(line_text(&combined[0]), "/capabilities");
    assert!(line_is_default_blank(&combined[1]));
    assert_eq!(line_text(&combined[2]), "! true");
    assert!(line_is_default_blank(&combined[3]));
}

#[test]
fn user_bar_trailing_blank_dedups_before_command_output() {
    let command = TurnBlock::UserBar {
        text: "! pwd".to_string(),
    };
    let mut combined = Vec::new();
    let mut last_blank = true;
    let mut last_kind = None;

    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        command.kind(),
        vec![Line::raw("! pwd")],
        block_needs_trailing_blank(&command),
    );
    append_rendered_block(
        &mut combined,
        &mut last_blank,
        &mut last_kind,
        BlockKind::System,
        vec![Line::raw("$ pwd")],
        false,
    );

    assert_eq!(combined.len(), 3);
    assert_eq!(line_text(&combined[0]), "! pwd");
    assert!(line_is_default_blank(&combined[1]));
    assert_eq!(line_text(&combined[2]), "$ pwd");
}
