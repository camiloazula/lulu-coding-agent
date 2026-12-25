//! The list sheets drawn into a
//! buffer: sessions, skills, capabilities, context, status and keys.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Modifier;

use super::*;
use crate::panels::sheet::{RowKind, SheetOwner};
use crate::panels::{ContextSheet, KeysSheet, SessionsSheet, SkillsSheet, StatusSheet};

const WIDTH: u16 = 80;

/// `owner`'s sheet drawn `WIDTH` wide at the height it asks for, in the
/// default theme: its rows inside the box, trimmed at the end.
fn inner(owner: &impl SheetOwner) -> (Buffer, Vec<String>) {
    let sheet = owner.sheet();
    let area = Rect::new(0, 0, WIDTH, sheet.height());
    let mut buffer = Buffer::empty(area);
    sheet.render(&mut Frame::for_test(&mut buffer), area, true);
    let rows = rows(&buffer)
        .iter()
        .map(|row| inside(row).trim_end().to_string())
        .collect();
    (buffer, rows)
}

/// The first row that contains `text`, and its place among the rows.
fn line(rows: &[String], text: &str) -> (usize, String) {
    let (at, row) = rows
        .iter()
        .enumerate()
        .find(|(_, row)| row.contains(text))
        .unwrap_or_else(|| panic!("no `{text}`: {rows:#?}"));
    (at, row.clone())
}

/// The style of the first cell of `text` where the buffer shows it.
fn style_of(buffer: &Buffer, text: &str) -> ratatui::style::Style {
    let (y, row) = (0..buffer.area.height)
        .map(|y| (y, row_at(buffer, y)))
        .find(|(_, row)| row.contains(text))
        .unwrap_or_else(|| panic!("no `{text}`: {:#?}", rows(buffer)));
    let x = crate::ui_text::display_width(&row[..row.find(text).unwrap()]) as u16;
    style_at(buffer, x, y)
}

fn press(owner: &mut impl SheetOwner, key: KeyEvent) -> crate::panels::PanelAction {
    let cfg = std::sync::Arc::new(Config::default());
    let mut global = std::sync::Arc::clone(&cfg);
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let mut cfg = cfg;
    SheetOwner::take_key(owner, key, &mut cfg, &mut global, &writer)
}

fn session(id: &str, title: Option<&str>, turns: usize) -> agent::capabilities_core::SessionMeta {
    agent::capabilities_core::SessionMeta {
        id: id.to_string(),
        timestamp: "2026-09-28T14:03:11Z".to_string(),
        model: "openai:gpt".to_string(),
        cwd: "/work/lulu".to_string(),
        turns,
        title: title.map(str::to_string),
        archived: false,
        pinned: None,
    }
}

/// `/resume --archived` opens the sheet on the archived sessions alone, each
/// row marked `archived`; with none, the note says how a session gets there.
#[test]
fn the_archived_sheet_marks_each_row_and_says_how_a_session_gets_there() {
    let mut away = session("3fa2c1", Some("Turns end early"), 3);
    away.archived = true;
    let sheet = SessionsSheet::archived(vec![away]);
    let (_, rows) = inner(&sheet);
    assert!(line(&rows, "Archived sessions")
        .1
        .starts_with(" Archived sessions"));
    assert_eq!(
        line(&rows, "Turns end early").1,
        format!(
            "  › {:<17}3 turns · 2026-09-28 14:03 · archived",
            "Turns end early"
        )
    );
    let (_, rows) = inner(&SessionsSheet::archived(Vec::new()));
    assert!(
        rows.iter().any(|row| row.contains("No archived sessions")),
        "{rows:#?}"
    );
}

/// A pinned session's row carries `pinned` after its turns and its date, the
/// way an archived one carries `archived`; the sheet keeps the order it is
/// given (the pinned come first from `agent::sessions::pinned_first`).
#[test]
fn the_sessions_sheet_marks_a_pinned_row() {
    let mut pinned = session("3fa2c1", Some("Turns end early"), 3);
    pinned.pinned = Some(1);
    let sheet = SessionsSheet::new(vec![pinned, session("9b0e77", Some("Newer work"), 1)]);
    let (_, rows) = inner(&sheet);
    let (first, row) = line(&rows, "Turns end early");
    assert_eq!(
        row,
        format!(
            "  › {:<17}3 turns · 2026-09-28 14:03 · pinned",
            "Turns end early"
        )
    );
    let (second, row) = line(&rows, "Newer work");
    assert!(first < second, "the pinned row is first: {rows:#?}");
    assert_eq!(
        row,
        format!("    {:<17}1 turn · 2026-09-28 14:03", "Newer work")
    );
}

/// Each session: its title (its id without one), its turns and when it was
/// saved; `enter` loads it. `ctrl+d` asks on the detail line, naming the
/// session, and only `enter` answers; `esc` keeps it.
#[test]
fn the_sessions_sheet_loads_and_asks_before_deleting() {
    let theme = Theme::default();
    let mut sheet = SessionsSheet::new(vec![
        session("3fa2c1", Some("Turns end early"), 3),
        session("9b0e77", None, 1),
    ]);
    let (_, rows) = inner(&sheet);
    let (_, title) = line(&rows, "Sessions");
    assert!(
        title.starts_with(" Sessions   saved in ~/.lulu/sessions"),
        "{title}"
    );
    assert!(title.ends_with("esc close"), "{title}");
    assert_eq!(
        line(&rows, "Turns end early").1,
        format!("  › {:<17}3 turns · 2026-09-28 14:03", "Turns end early")
    );
    assert_eq!(
        line(&rows, "9b0e77").1,
        format!("    {:<17}1 turn · 2026-09-28 14:03", "9b0e77")
    );
    assert_eq!(
        rows[rows.len() - 4],
        " 3fa2c1 · openai:gpt · /work/lulu",
        "the detail line"
    );
    assert_eq!(
        rows[rows.len() - 2],
        " ↑↓ move  ·  enter load  ·  ctrl+d delete  ·  esc close"
    );
    assert!(matches!(
        press(&mut sheet, KeyEvent::from(KeyCode::Char('d'))),
        crate::panels::PanelAction::None
    ));
    press(&mut sheet, KeyEvent::from(KeyCode::Backspace));

    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert!(matches!(
        press(&mut sheet, ctrl_d),
        crate::panels::PanelAction::None
    ));
    let (buffer, rows) = inner(&sheet);
    assert_eq!(
        rows[rows.len() - 4],
        " ⊘ Delete session 3fa2c1?  Turns end early"
    );
    assert_eq!(rows[rows.len() - 2], " enter delete  ·  esc keep");
    let question = style_of(&buffer, "Delete session");
    assert_eq!(question.fg, Some(theme.warn));
    assert!(question.add_modifier.contains(Modifier::BOLD));
    assert_eq!(style_of(&buffer, "?  Turns end").fg, Some(theme.warn));
    assert_eq!(style_of(&buffer, "Turns end early").fg, Some(theme.text));
    assert_eq!(style_of(&buffer, "  Turns end early").fg, Some(theme.muted));

    // `esc` keeps it; the question again, then `enter`, deletes it.
    assert!(matches!(
        press(&mut sheet, KeyEvent::from(KeyCode::Esc)),
        crate::panels::PanelAction::None
    ));
    assert_eq!(sheet.session_ids(), ["3fa2c1", "9b0e77"]);
    press(&mut sheet, ctrl_d);
    assert!(matches!(
        press(&mut sheet, KeyEvent::from(KeyCode::Enter)),
        crate::panels::PanelAction::DeleteSession(id) if id == "3fa2c1"
    ));
    assert!(matches!(
        press(&mut sheet, KeyEvent::from(KeyCode::Enter)),
        crate::panels::PanelAction::LoadSession(id) if id == "3fa2c1"
    ));
    sheet.remove_session("3fa2c1");
    let (_, rows) = inner(&sheet);
    assert!(
        line(&rows, "9b0e77").1.starts_with("  › 9b0e77"),
        "{rows:#?}"
    );
}

/// Every skill is a switch, said in words (`on`, `off`); its trust and folder
/// are on the detail line, and each folder the session reads is a row with
/// how many skills it holds. No retired checkbox or half-circle glyph stands
/// in.
#[test]
fn the_skills_panel_says_on_off_trust_and_folder_in_words() {
    crate::panels::plugins::testing::fixtures::scratch_home();
    let workspace = tempfile::tempdir().unwrap();
    let dir = workspace.path().join(".agents/skills/lint");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: lint\ndescription: Lints\n---\nBody\n",
    )
    .unwrap();
    let cfg = Config::default();
    let sheet = SkillsSheet::new(
        &cfg,
        agent::config::DEFAULT_PROFILE,
        std::sync::Arc::from(vec![workspace.path().to_path_buf()]),
    );
    let (_, rows) = inner(&sheet);
    assert!(rows[1].starts_with(" Skills   saved to ~/.lulu/config.yaml"));
    assert_eq!(line(&rows, "Project").1, " Project");
    let (_, row) = line(&rows, "lint");
    assert!(
        row.starts_with("  › lint ") && row.contains(" Lints "),
        "{row}"
    );
    assert!(row.ends_with("on"), "on until turned off: {row}");
    assert!(!row.contains(['☑', '☐', '◐', '●']), "{row}");
    // Every convention's folder is listed, so Reload sits below the fold:
    // `/skills reload` brings it up.
    let (_, rows_of_reload) = inner(
        &SkillsSheet::new(
            &cfg,
            agent::config::DEFAULT_PROFILE,
            std::sync::Arc::from(vec![workspace.path().to_path_buf()]),
        )
        .filtered("reload"),
    );
    let (_, reload) = line(&rows_of_reload, "Reload");
    assert!(
        reload.starts_with("  › Reload ") && reload.ends_with(" Look for skills again"),
        "{reload}"
    );
    let folder = rows
        .iter()
        .find(|row| row.trim_start().starts_with(".agents/skills"))
        .expect("the workspace folder row");
    assert!(
        folder.contains("  1 skill") && folder.ends_with("on"),
        "the folder counts it and says it is on: {folder}"
    );
    assert_eq!(
        rows[rows.len() - 4],
        " Asks before it loads · .agents/skills · shared with other agents",
        "{rows:#?}"
    );
    assert_eq!(
        rows[rows.len() - 2],
        " ↑↓ move  ·  enter turn on or off  ·  esc close"
    );
}

/// The context sheet: read-only, no filter, the model and its use of the
/// window, then each part with its share.
#[test]
fn the_context_sheet_shows_the_window_and_its_parts() {
    let breakdown = agent::ContextBreakdown {
        window_tokens: 100_000,
        used_tokens: 50_000,
        segments: vec![agent::ContextSegment {
            label: "Messages".to_string(),
            tokens: 40_000,
        }],
        plan: agent::capabilities_core::budget::WindowPlan::new(100_000),
        detail: agent::ContextDetail::default(),
    };
    let sheet = ContextSheet::new("openai:gpt".to_string(), &breakdown);
    let (_, rows) = inner(&sheet);
    let (_, title) = line(&rows, "Context");
    assert!(title.starts_with(" Context   read-only"), "{title}");
    assert!(!rows.iter().any(|row| row.contains("filter")), "{rows:#?}");
    assert!(line(&rows, "Model").1.ends_with("openai:gpt"), "{rows:#?}");
    assert!(
        line(&rows, "Used").1.ends_with("50k of 100k · 50%"),
        "{rows:#?}"
    );
    assert_eq!(line(&rows, "Window").1, " Window");
    assert!(
        line(&rows, "Messages").1.ends_with("40k · 40.0%"),
        "{rows:#?}"
    );
    assert!(line(&rows, "Free space").1.contains('%'), "{rows:#?}");
    assert_eq!(
        rows[rows.len() - 4],
        " Set the context window in the model's settings (/model)"
    );
    assert_eq!(rows[rows.len() - 2], " ↑↓ move  ·  esc close");
}

/// The status sheet: each section a group of facts, then the warnings,
/// the first focused (bold, on `raised`).
#[test]
fn the_status_sheet_groups_facts_and_opens_on_a_warning() {
    let theme = Theme::default();
    let report = agent::StatusReport {
        workspace: vec![agent::StatusRow::new("git", "main")],
        model: vec![agent::StatusRow::new("max tokens", "4096")],
        limits: Vec::new(),
        openai: Vec::new(),
        capabilities: Vec::new(),
        checks: vec![agent::StatusRow::new("tools", "ok")],
        warnings: vec!["No API key for openai.".to_string()],
    };
    let sheet = StatusSheet::new(report);
    let (buffer, rows) = inner(&sheet);
    assert!(rows[1].starts_with(" Status   read-only"), "{rows:#?}");
    for group in ["Project", "Model", "Checks", "Warnings"] {
        assert_eq!(line(&rows, group).1, format!(" {group}"), "{rows:#?}");
    }
    assert!(line(&rows, "Git").1.ends_with("main"), "{rows:#?}");
    assert!(line(&rows, "Max tokens").1.ends_with("4096"), "{rows:#?}");
    let (_, row) = line(&rows, "No API key");
    assert!(row.starts_with("  › No API key for openai."), "{row}");
    let style = style_of(&buffer, "No API key");
    assert!(style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(style.bg, Some(theme.raised));
    assert_eq!(rows[rows.len() - 2], " ↑↓ move  ·  esc close");

    let sheet = StatusSheet::unavailable("Status is unavailable because the agent stopped.");
    let (_, rows) = inner(&sheet);
    assert_eq!(line(&rows, "nothing").1.trim(), "nothing to show");
    assert_eq!(
        rows[rows.len() - 4],
        " Status is unavailable because the agent stopped."
    );
}

/// `/status` shows how many files the session's tools changed: the
/// io capability's own row for a session that wrote two files and edited one,
/// drawn in the Capabilities group.
#[tokio::test]
async fn the_status_sheet_counts_the_files_the_session_changed() {
    use agent::capabilities_core::{Capability, CapabilityContext};

    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("old.txt"), "one\n").unwrap();
    let io = capability_io::LocalIo::with_workspace(vec![workspace.path().to_path_buf()]).unwrap();
    let ctx = CapabilityContext::detached();
    let tools = io.tools();
    let call = |name: &'static str, args: serde_json::Value| {
        let tool = tools.iter().find(|tool| tool.def.name == name).unwrap();
        (tool.handler)(ctx.clone(), args)
    };
    call(
        "write",
        serde_json::json!({"path": "new.txt", "content": "x\n"}),
    )
    .await
    .unwrap();
    call(
        "edit",
        serde_json::json!({"path": "old.txt", "old_str": "one", "new_str": "two"}),
    )
    .await
    .unwrap();

    let sheet = StatusSheet::new(agent::StatusReport {
        workspace: Vec::new(),
        model: Vec::new(),
        limits: Vec::new(),
        openai: Vec::new(),
        capabilities: io.status_rows(&ctx),
        checks: Vec::new(),
        warnings: Vec::new(),
    });
    let (_, rows) = inner(&sheet);
    assert_eq!(line(&rows, "Capabilities").1, " Capabilities", "{rows:#?}");
    assert!(
        line(&rows, "Changed files")
            .1
            .ends_with("2 (1 modified, 1 added)"),
        "{rows:#?}"
    );
}

/// The keys sheet names the keys that changed: `ctrl+c` and `esc esc`
/// clear the input, one `esc` stops or closes, `?` opens this sheet,
/// `ctrl+c` stops; `ctrl+u` clears only a field.
/// Filtered, a command shows its syntax on the detail line and runs.
#[test]
fn the_keys_sheet_names_the_clear_and_esc_keys() {
    let mut sheet = KeysSheet::new(&[crate::slash::Cmd {
        name: "status".to_string(),
        description: "Show workspace, model, and configuration status".to_string(),
        usage: String::new(),
        aliases: vec!["st".to_string()],
        shortcut: None,
        keywords: Vec::new(),
    }]);
    let facts: Vec<(String, String, String)> = sheet
        .sheet()
        .rows()
        .iter()
        .filter(|row| matches!(row.kind, RowKind::Value { .. }))
        .map(|row| {
            (
                row.group.clone().unwrap_or_default(),
                row.label.clone(),
                row.description.clone(),
            )
        })
        .collect();
    let has = |group: &str, key: &str, words: &str| {
        facts
            .iter()
            .any(|fact| fact == &(group.to_string(), key.to_string(), words.to_string()))
    };
    assert!(has("Input", "esc esc/ctrl+c", "clear"), "{facts:#?}");
    assert!(has("Input", "ctrl+c", "clear"), "{facts:#?}");
    assert!(has("Input", "esc", "stop"), "{facts:#?}");
    assert!(has("Input", "?", "keys"), "{facts:#?}");
    assert!(has("Sheets", "esc", "close"), "{facts:#?}");
    assert!(has("Sheets", "ctrl+d", "delete"), "{facts:#?}");
    assert!(has("Sheets", "letters", "filter the list"), "{facts:#?}");
    assert!(
        has("Everywhere", "ctrl+c", "stop, or quit when pressed twice"),
        "{facts:#?}"
    );
    assert!(
        !facts
            .iter()
            .any(|(_, key, words)| key == "esc" && words.contains("clear")),
        "one esc never clears: {facts:#?}"
    );
    assert!(
        !facts
            .iter()
            .any(|(group, key, _)| group == "Input" && key.contains("ctrl+u")),
        "ctrl+u leaves the input alone: {facts:#?}"
    );

    // The first row, drawn: its group, the key, what it does.
    let (_, rows) = inner(&sheet);
    assert!(rows[1].starts_with(" Keys   read-only"), "{rows:#?}");
    assert_eq!(line(&rows, "Input").1, " Input");

    for ch in "esc esc".chars() {
        press(&mut sheet, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (_, rows) = inner(&sheet);
    // The input's clear, focused.
    let (_, row) = line(&rows, "› esc esc/ctrl+c");
    assert!(row.starts_with("  › esc esc/ctrl+c"), "{row}");
    assert!(row.contains("clear"), "{row}");
    assert_eq!(
        rows[rows.len() - 2],
        " esc close",
        "one row: nothing to move to"
    );

    for _ in 0.."esc esc".len() {
        press(&mut sheet, KeyEvent::from(KeyCode::Backspace));
    }

    // `ctrl+o expand` works where the input (with a step to open) or the
    // file picker has the keyboard, not in a sheet or a question: it is
    // never drawn under Everywhere.
    for ch in "expand".chars() {
        press(&mut sheet, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (_, rows) = inner(&sheet);
    assert_eq!(line(&rows, "Input").1, " Input");
    assert_eq!(line(&rows, "File picker").1, " File picker");
    assert!(line(&rows, "› ctrl+o").1.contains("expand"));
    assert!(
        !rows.iter().any(|row| row.contains("Everywhere")),
        "{rows:#?}"
    );
    for _ in 0.."expand".len() {
        press(&mut sheet, KeyEvent::from(KeyCode::Backspace));
    }

    // The detail view's keys have their group.
    for ch in "search".chars() {
        press(&mut sheet, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (_, rows) = inner(&sheet);
    assert_eq!(line(&rows, "Detail view").1, " Detail view");
    assert!(line(&rows, "› /").1.contains("search"), "{rows:#?}");
    assert!(
        line(&rows, "close the search").1.starts_with("    esc  "),
        "{rows:#?}"
    );
    for _ in 0.."search".len() {
        press(&mut sheet, KeyEvent::from(KeyCode::Backspace));
    }

    for ch in "/st".chars() {
        press(&mut sheet, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (_, rows) = inner(&sheet);
    let (_, row) = line(&rows, "› /status");
    // At 80 columns the description fits beside the keys' label column
    // (as wide as `esc esc/ctrl+c`); its alias is cut.
    assert!(
        row.ends_with("Show workspace, model, and configuration status · alias:…"),
        "{row}"
    );
    assert_eq!(line(&rows, "Commands").1, " Commands");
    assert_eq!(rows[rows.len() - 4], " /status", "the syntax");
    assert_eq!(rows[rows.len() - 2], " enter run  ·  esc close");
    assert!(matches!(
        press(&mut sheet, KeyEvent::from(KeyCode::Enter)),
        crate::panels::PanelAction::RunSlashCommand(command) if command == "/status"
    ));
}

/// The Folders group: a folder with a switch is a toggle with its words
/// beside the label (an off one says `off` by its switch alone), lulu's own
/// and a plugin's are quiet facts, and `ctrl+d` on a folder the user added
/// asks in the capability's words.
#[test]
fn the_skills_folders_say_their_words_and_ask_before_one_is_forgotten() {
    let mut sheet = crate::panels::skills::testing::listing();
    sheet.sheet_mut().set_focus("folder:~/shared-skills");
    let (_, rows) = inner(&sheet);
    let folder = |rows: &[String], label: &str| {
        rows.iter()
            .find(|row| {
                row.trim_start_matches([' ', '›'])
                    .trim_start()
                    .starts_with(label)
            })
            .cloned()
            .unwrap_or_else(|| panic!("no `{label}`: {rows:#?}"))
    };
    let words = |row: &str| {
        let row = row.replace('›', " ");
        row.split_whitespace().skip(1).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(words(&folder(&rows, "~/.lulu/skills")), "1 skill");
    assert_eq!(words(&folder(&rows, "~/.agents/skills")), "missing on");
    assert_eq!(words(&folder(&rows, "~/.claude/skills")), "off");
    assert_eq!(words(&folder(&rows, "~/shared-skills")), "3 skills on");
    assert_eq!(
        words(&folder(&rows, "~/.lulu/plugins/notes/skills")),
        "2 skills"
    );
    assert!(
        rows.iter()
            .any(|row| row == " Add a folder with /skills folder add <path>"),
        "{rows:#?}"
    );

    // `ctrl+d` on the folder the user added asks, in the capability's words.
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    press(&mut sheet, ctrl_d);
    let (_, rows) = inner(&sheet);
    let (_, asked) = line(&rows, "Stop reading");
    assert_eq!(
        asked.trim(),
        "⊘ Stop reading skills from ~/shared-skills? The folder stays on disk.",
        "{rows:#?}"
    );
}
