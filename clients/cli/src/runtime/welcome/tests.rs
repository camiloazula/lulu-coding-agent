//! The welcome block's facts and rows (§9.16).

use std::sync::Arc;

use super::*;

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn sample() -> Welcome {
    Welcome::sample()
}

/// A recent session's row at `width`: its title, then its facts ending
/// two columns before the edge.
fn recent_row(title: &str, facts: &str, width: usize) -> String {
    let gap = width - 4 - title.chars().count() - facts.chars().count() - 2;
    format!("    {title}{}{facts}", " ".repeat(gap))
}

#[test]
fn the_block_names_the_workspace_the_settings_and_the_recent_sessions() {
    let lines: Vec<String> = sample().lines(120).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            "",
            "  lulu  0.1.0",
            "  ~/Development/lulu-coding-agent · main · Rust",
            "",
            "  Model     openai · nemotron-3.5-lightning",
            "  Mode      default  Confirm every file write/edit and shell command before it runs.",
            "  Effort    low",
            "  Guide     CLAUDE.md → GUIDELINES.md",
            "",
            "  Recent",
            &recent_row(
                "Turns end early: the model announces a tool call",
                "2h ago · 14 turns",
                120
            ),
            &recent_row(
                "Add a --json flag to the status command",
                "yesterday · 6 turns",
                120
            ),
            &recent_row(
                "Why acp does not register every capability",
                "3 days ago · 9 turns",
                120
            ),
            "    /resume open a recent session",
            "",
        ]
    );
}

#[test]
fn the_block_never_overflows_and_a_title_gives_way_to_its_facts() {
    for width in [1, 20, 50, 80, 120] {
        for line in sample().lines(width) {
            assert!(
                crate::ui_text::line_width(&line) <= width,
                "{width}: {}",
                text(&line)
            );
        }
    }
    let lines = sample().lines(50);
    let recent = lines
        .iter()
        .map(text)
        .find(|line| line.contains("2h ago"))
        .unwrap();
    assert!(recent.ends_with("2h ago · 14 turns"), "{recent}");
    assert!(recent.starts_with("    Turns end early"), "{recent}");
    assert!(recent.contains('…'), "{recent}");
}

#[test]
fn without_a_model_a_guide_or_sessions_it_says_so_and_skips_recent() {
    let bare = Welcome {
        model: None,
        guide: Vec::new(),
        recent: Vec::new(),
        branch: None,
        languages: Vec::new(),
        ..sample()
    };
    let lines: Vec<String> = bare.lines(80).iter().map(text).collect();
    assert!(
        lines.contains(&"  Model     not set".to_string()),
        "{lines:#?}"
    );
    assert!(
        lines.contains(&"  Guide     not set".to_string()),
        "{lines:#?}"
    );
    assert!(lines.contains(&"  ~/Development/lulu-coding-agent".to_string()));
    assert!(
        !lines.iter().any(|line| line.contains("Recent")),
        "{lines:#?}"
    );
    assert!(!lines.iter().any(|line| line.contains("/resume")));
}

/// `lulu` in accent bold, the version and facts in `hint`, the recent
/// command in bold text: tokens only.
#[test]
fn the_block_is_drawn_in_its_tokens() {
    let t = theme();
    let lines = sample().lines(120);
    let lulu = &lines[1].spans[1];
    assert_eq!(lulu.content, "lulu");
    assert_eq!(lulu.style.fg, Some(t.accent));
    assert!(lulu.style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(lines[1].spans[2].style.fg, Some(t.hint));
    assert_eq!(lines[2].spans[1].style.fg, Some(t.muted));
    let resume = lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .find(|span| span.content == "/resume")
        .unwrap();
    assert_eq!(resume.style.fg, Some(t.text));
    assert!(resume.style.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn the_branch_is_read_from_the_repository_holding_the_workspace() {
    let repo = tempfile::tempdir().unwrap();
    let git = repo.path().join(".git");
    std::fs::create_dir(&git).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/feat/palette\n").unwrap();
    let nested = repo.path().join("clients/cli");
    std::fs::create_dir_all(&nested).unwrap();
    assert_eq!(git_branch(repo.path()).as_deref(), Some("feat/palette"));
    assert_eq!(git_branch(&nested).as_deref(), Some("feat/palette"));

    std::fs::write(git.join("HEAD"), "0123456789abcdef\n").unwrap();
    assert_eq!(git_branch(repo.path()), None, "a detached HEAD");

    // A worktree's `.git` is a file naming its git folder.
    let worktree = tempfile::tempdir().unwrap();
    let admin = repo.path().join("worktrees/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        worktree.path().join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .unwrap();
    assert_eq!(git_branch(worktree.path()).as_deref(), Some("main"));
    std::fs::write(worktree.path().join(".git"), "not a pointer").unwrap();
    assert_eq!(git_branch(worktree.path()), None);
}

/// Gathered from the app: its workspace, the session's mode and effort, the
/// model, the profile's guide, and the newest sessions first.
#[test]
fn the_block_is_gathered_from_the_app_and_the_saved_sessions() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("AGENTS.md"), "Read GUIDES.md").unwrap();
    std::fs::write(workspace.path().join("GUIDES.md"), "# Rules").unwrap();
    let app = App::new_with_workspace_dirs(
        Some("openai:nemotron".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
        Arc::from(vec![workspace.path().to_path_buf()]),
    );
    let now = chrono::DateTime::parse_from_rfc3339("2026-09-29T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let session = |id: &str, turns| SessionMeta {
        id: id.to_string(),
        timestamp: "2026-09-29T10:00:00Z".to_string(),
        model: String::new(),
        cwd: String::new(),
        turns,
        title: None,
    };
    let sessions: Vec<SessionMeta> = (1..=4).map(|n| session(&format!("s{n}"), n)).collect();
    let welcome = Welcome::gather(&app, vec!["rust".into(), "markdown".into()], &sessions, now);
    assert_eq!(welcome.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(welcome.model.as_deref(), Some("openai · nemotron"));
    assert_eq!(welcome.mode, "default");
    assert_eq!(welcome.effort, app.thinking_level());
    assert_eq!(welcome.guide, ["AGENTS.md", "GUIDES.md"]);
    assert_eq!(welcome.languages, ["Rust", "Markdown"]);
    assert_eq!(welcome.branch, None);
    assert_eq!(
        welcome.recent,
        [
            Recent {
                title: "s1".to_string(),
                facts: "2h ago · 1 turn".to_string()
            },
            Recent {
                title: "s2".to_string(),
                facts: "2h ago · 2 turns".to_string()
            },
            Recent {
                title: "s3".to_string(),
                facts: "2h ago · 3 turns".to_string()
            },
        ]
    );
}
