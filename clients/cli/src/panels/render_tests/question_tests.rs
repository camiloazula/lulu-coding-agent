//! The question card as the `approval` and `states` mockups draw it: an
//! approval with its preview and three choices, an edit's diff, a confirmation,
//! in dark and light, with the status line under it.

use std::path::Path;

use ratatui::style::Modifier;

use super::*;
use crate::app::question::Confirmed;
use crate::app::{ApprovalPrompt, Confirmation};

/// A running turn waiting on `prompt`.
pub(super) fn asking(prompt: ApprovalPrompt) -> crate::app::App {
    let mut app = status_app();
    app.start_stream();
    app.turn.approval_prompt = Some(prompt);
    app
}

/// The approval mockup's question, with no free argument, in a folder.
pub(super) fn run_tests() -> ApprovalPrompt {
    ApprovalPrompt::new(
        1,
        "bash".to_string(),
        serde_json::json!({ "command": "cargo test --workspace" }),
        Some("cargo test".to_string()),
        Path::new("/work/lulu-coding-agent"),
    )
}

/// The card's rows at `width`: its borders in the content column, each row
/// `left` then `right` flush with the padding.
fn card(width: u16, rows: &[(&str, &str)]) -> Vec<String> {
    let inner = usize::from(width) - 8;
    let mut out = vec![format!("  ╭{}╮", "─".repeat(inner + 2))];
    for (left, right) in rows {
        let gap = inner - left.chars().count() - right.chars().count();
        out.push(format!("  │ {left}{}{right} │", " ".repeat(gap)));
    }
    out.push(format!("  ╰{}╯", "─".repeat(inner + 2)));
    out
}

/// The card's folder line for `/work`, as this platform spells a folder.
pub(super) const IN_WORK: &str = if cfg!(windows) {
    r"in \work"
} else {
    "in /work"
};

/// The same for the folder of [`run_tests`].
pub(super) const IN_RUN_FOLDER: &str = if cfg!(windows) {
    r"in \work\lulu-coding-agent"
} else {
    "in /work/lulu-coding-agent"
};

/// Where `text` starts on the rows of `buffer`: its row and column.
fn find(buffer: &Buffer, text: &str) -> (u16, u16) {
    for y in 0..buffer.area.height {
        let row: Vec<String> = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect();
        for x in 0..row.len() {
            if row[x..].concat().starts_with(text) {
                return (y, u16::try_from(x).unwrap());
            }
        }
    }
    panic!("{text:?} is not drawn");
}

/// The style of the first cell of `text`.
fn style_of(buffer: &Buffer, text: &str) -> ratatui::style::Style {
    let (y, x) = find(buffer, text);
    buffer[(x, y)].style()
}

/// The approval mockup at 120 and 80 columns: the card in `warn` above the
/// disabled input, its keys under it, the status line last.
#[test]
fn an_approval_is_a_card_with_its_preview_and_three_choices() {
    for width in [120, 80] {
        let mut app = asking(run_tests());
        let text = draw_live_area(&mut app, width);
        let mut expected = card(
            width,
            &[
                ("⊘ Run a command?", "manual mode asks before commands"),
                ("  $ cargo test --workspace", ""),
                (&format!("  {IN_RUN_FOLDER}"), ""),
                (" › Allow once", "y "),
                ("   Allow cargo test for this session", "a "),
                ("   Deny, and tell Lulu why", "n "),
            ],
        );
        expected.push("  ↑↓ move  ·  enter choose  ·  esc deny".to_string());
        let start = text
            .iter()
            .position(|row| row.starts_with("  ╭"))
            .expect("the card");
        assert_eq!(text[start..start + expected.len()], expected, "{width}");
        let below = &text[start + expected.len()..];
        assert_eq!(
            inside(below[1].trim()).trim(),
            "❯ Answer the question above to continue",
            "{width}: the disabled input follows"
        );
        assert!(
            text.iter().any(|row| row.starts_with("│ ‖ Manual")),
            "{width}: the status line is in the box"
        );
    }
}

/// The card's colours, dark and light: a `warn` border and title, the reason
/// and the folder in `hint`, the command bold, the focused choice bold on
/// `raised` behind an accent `›`, the rule's words as inline code, the
/// letters bold in `text`.
#[test]
fn the_approval_card_draws_from_its_tokens() {
    for theme in [
        Theme::default(),
        Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard),
    ] {
        with_theme(theme, || {
            let mut app = asking(run_tests());
            let buffer = live_area_buffer(&mut app, 120);
            assert_eq!(style_of(&buffer, "╭").fg, Some(theme.warn));
            assert_eq!(style_of(&buffer, "│ ⊘").fg, Some(theme.warn));
            let title = style_of(&buffer, "Run a command?");
            assert_eq!(title.fg, Some(theme.warn));
            assert!(title.add_modifier.contains(Modifier::BOLD));
            assert_eq!(style_of(&buffer, "manual mode").fg, Some(theme.hint));
            assert_eq!(style_of(&buffer, "$ cargo").fg, Some(theme.muted));
            let command = style_of(&buffer, "cargo test --workspace");
            assert_eq!(command.fg, Some(theme.text));
            assert!(command.add_modifier.contains(Modifier::BOLD));
            assert_eq!(style_of(&buffer, IN_WORK).fg, Some(theme.hint));

            let focus = style_of(&buffer, "›");
            assert_eq!(
                (focus.fg, focus.bg),
                (Some(theme.accent), Some(theme.raised))
            );
            let focused = style_of(&buffer, "Allow once");
            assert_eq!(focused.bg, Some(theme.raised));
            assert!(focused.add_modifier.contains(Modifier::BOLD));
            let (y, _) = find(&buffer, "Allow once");
            assert_eq!(buffer[(114, y)].symbol(), "y");
            assert_eq!(
                buffer[(114, y)].style().bg,
                Some(theme.raised),
                "the whole row"
            );

            let other = style_of(&buffer, "Allow cargo");
            assert!(!other.add_modifier.contains(Modifier::BOLD));
            let rule = style_of(&buffer, "cargo test for");
            assert_eq!(
                (rule.fg, rule.bg),
                (Some(theme.accent), Some(theme.accent_soft))
            );
            let (y, _) = find(&buffer, "Deny, and tell");
            let letter = buffer[(114, y)].clone();
            assert_eq!(letter.symbol(), "n");
            assert_eq!(letter.style().fg, Some(theme.text));
            assert!(letter.style().add_modifier.contains(Modifier::BOLD));
        });
    }
}

/// `↓` moves the focus: the second choice is the one on `raised`.
#[test]
fn moving_the_focus_moves_the_raised_row() {
    let theme = Theme::default();
    with_theme(theme, || {
        let mut app = asking(run_tests());
        crate::events::key_events::press_key(
            &mut app,
            crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Down),
        );
        let buffer = live_area_buffer(&mut app, 120);
        let text = rows(&buffer);
        assert!(
            text.iter().any(|row| row.contains(" › Allow cargo test")),
            "{text:#?}"
        );
        assert!(
            text.iter().any(|row| row.contains("│    Allow once")),
            "{text:#?}"
        );
        assert_ne!(style_of(&buffer, "Allow once").bg, Some(theme.raised));
    });
}

/// A call no rule can cover offers two choices, and `a` is not drawn.
#[test]
fn a_compound_command_offers_no_session_choice() {
    let prompt = ApprovalPrompt::new(
        1,
        "bash".to_string(),
        serde_json::json!({ "command": "cargo test && cargo build" }),
        None,
        Path::new("/work"),
    );
    let text = draw_live_area(&mut asking(prompt), 80);
    assert!(
        !text.iter().any(|row| row.contains("for this session")),
        "{text:#?}"
    );
    let choices: Vec<&String> = text
        .iter()
        .filter(|row| {
            [" y  │", " a  │", " n  │"]
                .iter()
                .any(|letter| row.ends_with(letter))
        })
        .collect();
    assert_eq!(choices.len(), 2, "{text:#?}");
}

/// A command the gate judged risky shows a row under it for each reason,
/// the reason and the argument it is about, and offers allow once and deny
/// only.
#[test]
fn a_risky_command_shows_its_findings_and_offers_no_session_choice() {
    let prompt = ApprovalPrompt::new(
        1,
        "bash".to_string(),
        serde_json::json!({ "command": "rm -rf ~ && sudo reboot" }),
        None,
        Path::new("/work"),
    )
    .with_findings(vec![
        agent::model::RiskFinding {
            rule: "delete".to_string(),
            reason: "deletes your home directory".to_string(),
            target: Some("~".to_string()),
            instead: None,
        },
        agent::model::RiskFinding {
            rule: "stop_system".to_string(),
            reason: "restarts the computer".to_string(),
            target: None,
            instead: None,
        },
    ]);
    let text = draw_live_area(&mut asking(prompt), 80);
    let at = |needle: &str| {
        text.iter()
            .position(|row| row.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} is not drawn: {text:#?}"))
    };
    let command = at("$ rm -rf ~ && sudo reboot");
    assert_eq!(at(IN_WORK), command + 1);
    assert!(text[command + 2].contains("deletes your home directory · ~"));
    assert!(text[command + 3].contains("restarts the computer"));
    assert!(!text[command + 3].contains('·'), "no target, no separator");
    assert!(at("Allow once") > command + 3, "the choices come after");
    assert!(
        !text.iter().any(|row| row.contains("for this session")),
        "{text:#?}"
    );
}

/// Skills' trust prompt offers its skill for the session, the one grant an
/// allow for the session makes, never the `use_skill` tool as a whole.
#[test]
fn a_skill_trust_prompt_offers_its_skill_for_the_session() {
    let prompt = ApprovalPrompt::for_test(
        1,
        "use_skill",
        serde_json::json!({ "skill": "review", "root": "project", "content_hash": "ab12" }),
    );
    let text = draw_live_area(&mut asking(prompt), 80).join("\n");
    assert!(text.contains("⊘ Use a skill?"), "{text}");
    assert!(text.contains("Allow once"), "{text}");
    assert!(text.contains("Allow review for this session"), "{text}");
    assert!(!text.contains("Allow use_skill"), "{text}");
}

/// An edit shows its diff (a step's diff rows) under the file and its counts,
/// folded after six rows so the card fits a short terminal; a new file
/// shows its first three rows.
#[test]
fn an_edit_previews_its_diff_and_a_new_file_its_first_rows() {
    let dir = tempfile::TempDir::new().unwrap();
    let before = (1..=30).fold(String::new(), |text, n| {
        text + &format!("let v{n} = {n};\n")
    });
    std::fs::write(dir.path().join("lib.rs"), &before).unwrap();
    let edit = ApprovalPrompt::new(
        1,
        "edit".to_string(),
        serde_json::json!({
            "path": "lib.rs",
            "old_str": "let v10 = 10;\nlet v11 = 11;\nlet v12 = 12;\n",
            "new_str": "let v10 = 100;\nlet v11 = 110;\nlet v12 = 120;\n",
        }),
        Some("edit".to_string()),
        dir.path(),
    );
    let text = draw_live_area(&mut asking(edit), 120);
    let joined = text.join("\n");
    assert!(joined.contains("⊘ Edit a file?"), "{joined}");
    assert!(joined.contains("manual mode asks before edits"), "{joined}");
    let path_row = text.iter().find(|row| row.contains("lib.rs")).unwrap();
    assert!(
        path_row.trim_end_matches(" │").ends_with("+3 −3"),
        "{path_row}"
    );
    assert!(joined.contains("⋯ lines 9–13"), "a hunk header: {joined}");
    assert!(joined.contains("−  let v10 = 10;"), "{joined}");
    assert!(
        joined.contains("… 3 more lines"),
        "folded after six rows: {joined}"
    );
    assert!(joined.contains("Allow edit for this session"), "{joined}");

    let create = ApprovalPrompt::new(
        2,
        "write".to_string(),
        serde_json::json!({ "path": "new.rs", "content": "a\nb\nc\nd\ne\n" }),
        Some("write".to_string()),
        dir.path(),
    );
    let text = draw_live_area(&mut asking(create), 120).join("\n");
    assert!(text.contains("⊘ Create a file?"), "{text}");
    assert!(text.contains("+  c"), "{text}");
    assert!(!text.contains("+  d"), "three rows: {text}");
    assert!(text.contains("… 2 more lines"), "{text}");
    // The card has the keyboard: its fold names no key it does not take.
    assert!(!text.contains("ctrl+o"), "{text}");

    let over = ApprovalPrompt::new(
        3,
        "write".to_string(),
        serde_json::json!({ "path": "lib.rs", "content": "fresh\n" }),
        None,
        dir.path(),
    );
    assert_eq!(
        over.title(),
        "Edit a file?",
        "a write over a file is an edit"
    );
}

/// `/resume delete <id>` asks with the states mockup's card: the question
/// and what it deletes, then `enter delete · esc keep` inside the card; the
/// input is disabled and the status line stays last.
#[test]
fn a_confirmation_is_a_card_with_its_keys_inside() {
    let theme = Theme::default();
    with_theme(theme, || {
        let mut app = status_app();
        app.confirmation = Some(Confirmation {
            question: "Delete session 3fa2c1".to_string(),
            detail: "Turns end early: the model announces a tool call".to_string(),
            action: Confirmed::DeleteSession("3fa2c1".to_string()),
        });
        let buffer = live_area_buffer(&mut app, 120);
        let text = rows(&buffer);
        let start = text.iter().position(|row| row.starts_with("  ╭")).unwrap();
        assert_eq!(
            text[start..start + 4],
            card(
                120,
                &[
                    (
                        "⊘ Delete session 3fa2c1?  Turns end early: the model announces a tool call",
                        ""
                    ),
                    ("enter delete  ·  esc keep", ""),
                ]
            )
        );
        assert_eq!(style_of(&buffer, "Delete session").fg, Some(theme.warn));
        assert_eq!(style_of(&buffer, "Turns end").fg, Some(theme.muted));
        assert_eq!(style_of(&buffer, "enter delete").fg, Some(theme.text));
        assert!(
            text.iter()
                .any(|row| row.contains("Answer the question above")),
            "{text:#?}"
        );
        assert!(status_row(&buffer).starts_with("  ‖ Manual"));
    });
}
