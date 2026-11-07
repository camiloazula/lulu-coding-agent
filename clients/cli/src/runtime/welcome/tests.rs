//! The welcome block's facts and rows (§9.16).

use std::sync::Arc;

use super::*;

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn sample() -> Welcome {
    Welcome::sample()
}

/// `count` blank columns.
fn blank(count: usize) -> String {
    " ".repeat(count)
}

/// At 100 columns and up: the 46-column logo in the gutter, four blank
/// columns, then the details beside its seven rows (the third blank, the
/// fourth beside the logo's blank row); a row too long is cut with `…` two
/// columns before the edge.
#[test]
fn the_block_names_lulu_the_workspace_and_the_settings_beside_the_logo() {
    let lines: Vec<String> = sample().lines(120).iter().map(text).collect();
    let at = blank(52);
    assert_eq!(
        lines,
        [
            String::new(),
            format!("{at}lulu  0.1.0  ·  coding agent for local LLMs"),
            format!("{at}~/Development/lulu-coding-agent  ·  main  ·  Rust"),
            String::new(),
            format!("{at}Model   openai · nemotron-3.5-lightning"),
            format!("{at}Mode    ● Manual  Asks before anything that changes the machine o…"),
            format!("{at}Reason  Effort: low"),
            format!("{at}Guide   CLAUDE.md"),
            String::new(),
        ]
    );
    assert_eq!(LARGE.width(), 46);
    assert_eq!(SMALL.width(), 27);
}

/// From 60 to 99 columns: the 27-column logo, five rows beside it, no Guide.
#[test]
fn a_compact_terminal_has_the_small_logo_and_no_guide() {
    let lines: Vec<String> = sample().lines(80).iter().map(text).collect();
    let at = blank(33);
    assert_eq!(
        lines,
        [
            String::new(),
            format!("{at}lulu  0.1.0  ·  coding agent for local LLMs"),
            format!("{at}…/lulu-coding-agent  ·  main  ·  Rust"),
            format!("{at}Model   openai · nemotron-3.5-lightning"),
            format!("{at}Mode    ● Manual  Asks before anything that …"),
            format!("{at}Reason  Effort: low"),
            String::new(),
        ]
    );
}

/// Under 60 columns: the prompt mark, `lulu` and the workspace beside it,
/// then the Model and Mode rows under it.
#[test]
fn a_minimal_terminal_has_the_prompt_mark() {
    let lines: Vec<String> = sample().lines(50).iter().map(text).collect();
    let at = blank(16);
    assert_eq!(
        lines,
        [
            String::new(),
            "  ╭────────╮".to_string(),
            "  │  ❯     │    lulu  0.1.0".to_string(),
            "  │        │    ~/Development/lulu-coding-agent".to_string(),
            "  ╰────────╯".to_string(),
            String::new(),
            "  Model   openai · nemotron-3.5-lightning".to_string(),
            "  Mode    ● Manual  Asks before anything that c…".to_string(),
            String::new(),
        ]
    );
    assert_eq!(at.len(), GUTTER + MARK_WIDTH + GAP);
}

/// No row is wider than the terminal, and every row ends two columns
/// before its edge.
#[test]
fn the_block_never_overflows() {
    for width in [1, 2, 12, 20, 50, 59, 60, 80, 99, 100, 120, 200] {
        for line in sample().lines(width) {
            assert!(
                crate::ui_text::line_width(&line) <= width.saturating_sub(GUTTER),
                "{width}: {}",
                text(&line)
            );
        }
    }
}

/// The workspace gives up its leading folders before the branch and
/// languages, but never its own name.
#[test]
fn a_long_workspace_is_shortened_from_the_left() {
    let deep = Welcome {
        workspace: "~/Development/clients/acme/services/lulu-coding-agent".to_string(),
        branch: Some("feat/welcome-block-logo".to_string()),
        ..sample()
    };
    let lines: Vec<String> = deep.lines(120).iter().map(text).collect();
    assert_eq!(
        lines[2],
        format!(
            "{}…/services/lulu-coding-agent  ·  feat/welcome-block-logo  ·  Rust",
            blank(52)
        )
    );
    let lines: Vec<String> = deep.lines(70).iter().map(text).collect();
    assert_eq!(
        lines[2],
        format!("{}…/lulu-coding-agent  ·  feat/welco…", blank(33))
    );
}

#[test]
fn without_a_model_a_guide_or_facts_it_says_so() {
    let bare = Welcome {
        model: None,
        guide: Vec::new(),
        branch: None,
        languages: Vec::new(),
        ..sample()
    };
    for width in [120, 80, 50] {
        let lines: Vec<String> = bare.lines(width).iter().map(text).collect();
        assert!(
            lines.iter().any(|line| line.ends_with("Model   not set")),
            "{width}: {lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.ends_with("~/Development/lulu-coding-agent")),
            "{width}: {lines:#?}"
        );
    }
    let lines: Vec<String> = bare.lines(120).iter().map(text).collect();
    assert_eq!(lines[7], format!("{}Guide   not set", blank(52)));
}

/// A provider with no effort levels has no reasoning words: the Reason row
/// says `not set`, as for any unknown fact, never `Effort: low`.
#[test]
fn a_provider_without_effort_levels_has_no_reasoning_row_value() {
    let bare = Welcome {
        reasoning: String::new(),
        ..sample()
    };
    for width in [120, 80] {
        let lines: Vec<String> = bare.lines(width).iter().map(text).collect();
        assert!(
            lines.iter().any(|line| line.ends_with("Reason  not set")),
            "{width}: {lines:#?}"
        );
        assert!(
            lines.iter().all(|line| !line.contains("effort")),
            "{width}: {lines:#?}"
        );
    }
}

/// `lulu` in accent bold, the version and facts in `hint`, the path in
/// `muted`, labels in `hint` and values in `text`: tokens only.
#[test]
fn the_block_is_drawn_in_its_tokens() {
    let t = theme();
    let lines = sample().lines(120);
    let span = |row: usize, content: &str| {
        lines[row]
            .spans
            .iter()
            .find(|span| span.content.trim() == content)
            .unwrap_or_else(|| panic!("no {content:?} on row {row}"))
            .clone()
    };
    let lulu = span(1, "lulu");
    assert_eq!(lulu.style.fg, Some(t.accent));
    assert!(lulu.style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(span(1, "0.1.0").style.fg, Some(t.hint));
    assert_eq!(
        span(2, "~/Development/lulu-coding-agent").style.fg,
        Some(t.muted)
    );
    assert_eq!(span(2, "·  main").style.fg, Some(t.hint));
    assert_eq!(span(4, "Model").style.fg, Some(t.hint));
    assert_eq!(
        span(4, "openai · nemotron-3.5-lightning").style.fg,
        Some(t.text)
    );
}

/// The welcome shows the branch the workspace-context capability reads for each
/// request: a repository's, one found from a folder inside it, and a linked
/// worktree's, whose `.git` is a file naming its own git folder.
#[test]
fn the_branch_is_the_one_the_capability_reads_for_every_request() {
    fn branch_in(dir: &std::path::Path) -> Option<String> {
        let app = App::new_with_workspace_dirs(
            Some("openai:nemotron".parse().unwrap()),
            Arc::new(agent::Config::default()),
            Arc::new(agent::Config::default()),
            None,
            Vec::new(),
            Arc::from(vec![dir.to_path_buf()]),
        );
        Welcome::gather(&app, Vec::new()).branch
    }
    let repo = tempfile::tempdir().unwrap();
    let git = repo.path().join(".git");
    std::fs::create_dir(&git).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/feat/palette\n").unwrap();
    let nested = repo.path().join("clients/cli");
    std::fs::create_dir_all(&nested).unwrap();
    assert_eq!(branch_in(repo.path()).as_deref(), Some("feat/palette"));
    assert_eq!(branch_in(&nested).as_deref(), Some("feat/palette"));

    std::fs::write(git.join("HEAD"), "0123456789abcdef\n").unwrap();
    assert_eq!(branch_in(repo.path()), None, "a detached HEAD");

    // A worktree's `.git` is a file naming its git folder.
    let worktree = tempfile::tempdir().unwrap();
    let admin = repo.path().join("worktrees/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    // As `git worktree add` lays it out: the common dir, and the worktree
    // named back.
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", worktree.path().join(".git").display()),
    )
    .unwrap();
    std::fs::write(
        worktree.path().join(".git"),
        format!("gitdir: {}\n", admin.display()),
    )
    .unwrap();
    assert_eq!(branch_in(worktree.path()).as_deref(), Some("main"));
    assert_eq!(
        capability_workspace_context::branch_of(worktree.path()),
        branch_in(worktree.path()),
        "the same reading as the request's block"
    );
    std::fs::write(worktree.path().join(".git"), "not a pointer").unwrap();
    assert_eq!(branch_in(worktree.path()), None);
}

/// Gathered from the app: its workspace, the session's mode and effort, the
/// model and the profile's guide.
#[test]
fn the_block_is_gathered_from_the_app() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("AGENTS.md"), "Read GUIDES.md").unwrap();
    let app = App::new_with_workspace_dirs(
        Some("openai:nemotron".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
        Arc::from(vec![workspace.path().to_path_buf()]),
    );
    let welcome = Welcome::gather(&app, vec!["rust".into(), "markdown".into()]);
    assert_eq!(welcome.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(welcome.model.as_deref(), Some("openai · nemotron"));
    assert_eq!(welcome.mode, Mode::Auto, "a config that names no mode");
    assert_eq!(welcome.reasoning, app.reasoning_words());
    assert_eq!(welcome.guide, ["AGENTS.md"]);
    assert_eq!(welcome.languages, ["Rust", "Markdown"]);
    assert_eq!(welcome.branch, None);
}

/// A defined project's name leads the workspace row, in `text`, at every
/// width: `lulu · ~/Development/…`; the path still gives way first.
#[test]
fn a_defined_project_is_named_before_its_folder() {
    let named = Welcome {
        project: Some("lulu".to_string()),
        ..sample()
    };
    let rows = |width: usize| -> Vec<String> { named.lines(width).iter().map(text).collect() };
    assert_eq!(
        rows(120)[2],
        format!(
            "{}lulu · ~/Development/lulu-coding-agent  ·  main  ·  Rust",
            blank(52)
        )
    );
    assert_eq!(
        rows(80)[2],
        format!("{}lulu · …/lulu-coding-agent  ·  main  ·  Rust", blank(33))
    );
    assert_eq!(rows(50)[3], "  │        │    lulu · …/lulu-coding-agent");
    let t = theme();
    let lines = named.lines(120);
    let name = lines[2]
        .spans
        .iter()
        .find(|span| span.content == "lulu")
        .expect("the project's name");
    assert_eq!(name.style.fg, Some(t.text));
}

/// A long name takes at most half the row, cut with `…`: the path keeps its
/// own room and is shortened, never pushed out.
#[test]
fn a_long_project_name_leaves_the_path_its_room() {
    let named = Welcome {
        project: Some("a".repeat(60)),
        ..sample()
    };
    let row = text(&named.lines(80)[2]);
    // 45 columns of room beside the small logo: 22 for the name, then the
    // path down to its own folder's name; the row's end gives way, as for a
    // long workspace.
    assert_eq!(
        row,
        format!("{}{}… · …/lulu-coding-agent…", blank(33), "a".repeat(21))
    );
}

/// The name comes from the user's record of projects, for the folder lulu
/// starts in; a folder no entry names (or another project's source) has none.
#[test]
fn the_project_is_gathered_from_the_users_config() {
    let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut global = agent::Config::default();
    global.projects.push(agent::config::ProjectConfig {
        name: "lulu".to_string(),
        folders: vec![primary.path().to_path_buf(), source.path().to_path_buf()],
    });
    let global = Arc::new(global);
    let project_in = |dir: &std::path::Path| {
        let app = App::new_with_workspace_dirs(
            Some("openai:nemotron".parse().unwrap()),
            Arc::new(agent::Config::default()),
            Arc::clone(&global),
            None,
            Vec::new(),
            Arc::from(vec![dir.to_path_buf()]),
        );
        Welcome::gather(&app, Vec::new()).project
    };
    assert_eq!(project_in(primary.path()).as_deref(), Some("lulu"));
    assert_eq!(project_in(source.path()), None);
}
