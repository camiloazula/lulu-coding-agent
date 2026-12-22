//! Welcome tests of the details beside the neuron: their column, their width, where they are read.

use super::*;

/// The details start in column 21 (the gutter, the neuron, four columns) at
/// every width that has the neuron.
#[test]
fn the_details_start_in_one_column_at_every_width() {
    for width in [39, 50, 59, 60, 80, 99, 100, 120, 200] {
        let rows = sample().lines(width);
        let first = &rows[1];
        let before: usize = first
            .spans
            .iter()
            .take_while(|span| !span.content.starts_with("lulu"))
            .map(|span| crate::ui_text::display_width(&span.content))
            .sum();
        assert_eq!(before, GUTTER + NEURON.width() + GAP, "{width}");
        assert_eq!(before, 21);
    }
}

/// With fewer than `MIN_DETAILS` (16) columns for the details beside it the
/// neuron is left out and the details start at the gutter: 39 columns is the
/// least that keeps it (the gutter, 15, 4, 16 and the two free columns).
#[test]
fn a_terminal_too_narrow_for_the_details_beside_the_neuron_leaves_it_out() {
    assert_eq!(MIN_DETAILS, 16);
    assert_eq!(GUTTER + NEURON.width() + GAP + MIN_DETAILS + GUTTER, 39);
    let lines: Vec<String> = sample().lines(39).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            String::new(),
            beside_neuron(0, "lulu  0.1.0"),
            beside_neuron(1, "…/lulu-coding-a…"),
            beside_neuron(2, "main  ·  Rust  …"),
            beside_neuron(3, ""),
            String::new(),
        ]
    );
    let lines: Vec<String> = sample().lines(38).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            String::new(),
            "  lulu  0.1.0".to_string(),
            "  ~/Development/lulu-coding-agent".to_string(),
            "  main  ·  Rust  ·  CLAUDE.md".to_string(),
            String::new(),
        ]
    );
    for width in [38, 30, 20, 14] {
        for line in sample().lines(width) {
            assert!(
                line.spans
                    .iter()
                    .all(|span| !"▀▄█".chars().any(|glyph| span.content.contains(glyph))),
                "{width}: no neuron: {}",
                text(&line)
            );
        }
    }
}

/// No row is wider than the terminal, and every row ends two columns
/// before its edge.
#[test]
fn the_block_never_overflows() {
    for welcome in both_neurons() {
        for width in [1, 2, 12, 20, 38, 39, 50, 59, 60, 80, 99, 100, 120, 200] {
            for line in welcome.lines(width) {
                assert!(
                    crate::ui_text::line_width(&line) <= width.saturating_sub(GUTTER),
                    "terminal_app={} {width}: {}",
                    welcome.terminal_app,
                    text(&line)
                );
            }
        }
    }
}

/// The workspace gives up its leading folders to fit its row, but never
/// its own name; it has the whole details width to itself.
#[test]
fn a_long_workspace_is_shortened_from_the_left() {
    let deep = Welcome {
        workspace: "~/Development/clients/acme/team/services/lulu-coding-agent".to_string(),
        ..sample()
    };
    let folder = |width: usize| text(&deep.lines(width)[2]);
    assert_eq!(
        folder(120),
        beside_neuron(
            1,
            "~/Development/clients/acme/team/services/lulu-coding-agent"
        )
    );
    assert_eq!(
        folder(70),
        beside_neuron(1, "…/clients/acme/team/services/lulu-coding-agent")
    );
    assert_eq!(folder(50), beside_neuron(1, "…/lulu-coding-agent"));
}

/// `lulu` in accent bold, the version and tagline in `hint`, the path in
/// `muted`, the branch in `text`, the rest of the facts in `hint`: tokens
/// only.
#[test]
fn the_block_is_drawn_in_its_tokens() {
    let current_theme = theme();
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
    assert_eq!(lulu.style.fg, Some(current_theme.accent));
    assert!(lulu.style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(span(1, "0.1.0").style.fg, Some(current_theme.hint));
    assert_eq!(
        span(1, "·  coding agent for local LLMs").style.fg,
        Some(current_theme.hint)
    );
    assert_eq!(
        span(2, "~/Development/lulu-coding-agent").style.fg,
        Some(current_theme.muted)
    );
    assert_eq!(span(3, "main").style.fg, Some(current_theme.text));
    assert_eq!(span(3, "Rust").style.fg, Some(current_theme.hint));
    assert_eq!(span(3, "CLAUDE.md").style.fg, Some(current_theme.hint));
}

/// The branch and the path are read from disk: a control or bidi character in
/// either is shown as U+FFFD, not dropped, so the row cannot spell another
/// real folder or branch.
#[test]
fn a_hostile_branch_and_path_are_marked_not_dropped() {
    let repo = tempfile::tempdir().unwrap();
    // Windows names no file with a control character: a second bidi one there.
    let dir = repo.path().join(if cfg!(windows) {
        "w\u{2066}x\u{202e}y"
    } else {
        "w\u{1b}x\u{202e}y"
    });
    let git = dir.join(".git");
    std::fs::create_dir_all(&git).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/f\u{7}o\u{202e}o\n").unwrap();
    let app = App::new_with_workspace_dirs(
        Some("openai:nemotron".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        Vec::new(),
        Arc::from(vec![dir]),
    );
    let welcome = Welcome::gather(&app, Vec::new());
    assert_eq!(welcome.branch.as_deref(), Some("f\u{fffd}o\u{fffd}o"));
    assert!(
        welcome.workspace.ends_with("w\u{fffd}x\u{fffd}y"),
        "{}",
        welcome.workspace
    );
    assert_eq!(one_line("a\nb"), "a\u{fffd}b");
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

/// Gathered from the app: its workspace, branch, the languages and the
/// profile's guide.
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
    assert_eq!(welcome.guide, ["AGENTS.md"]);
    assert_eq!(welcome.languages, ["Rust", "Markdown"]);
    assert_eq!(welcome.branch, None);
}

/// A defined project's name leads the folder row, in `text`, at every
/// width: `lulu · ~/Development/…`; the path still gives way first.
#[test]
fn a_defined_project_is_named_before_its_folder() {
    let named = Welcome {
        project: Some("lulu".to_string()),
        ..sample()
    };
    let rows = |width: usize| -> Vec<String> { named.lines(width).iter().map(text).collect() };
    for width in [120, 80] {
        assert_eq!(
            rows(width)[2],
            beside_neuron(1, "lulu · ~/Development/lulu-coding-agent"),
            "{width}"
        );
    }
    assert_eq!(rows(50)[2], beside_neuron(1, "lulu · …/lulu-coding-agent"));
    let current_theme = theme();
    let lines = named.lines(120);
    let name = lines[2]
        .spans
        .iter()
        .find(|span| span.content == "lulu")
        .expect("the project's name");
    assert_eq!(name.style.fg, Some(current_theme.text));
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
    // 57 columns of room beside the neuron: 28 for the name, cut with `…`,
    // then the path.
    assert_eq!(
        row,
        beside_neuron(1, &format!("{}… · …/lulu-coding-agent", "a".repeat(27)))
    );
    // In 27 columns the path is shortened to its own folder's name and the
    // row's end gives way.
    let row = text(&named.lines(50)[2]);
    assert_eq!(
        row,
        beside_neuron(1, &format!("{}… · …/lulu-cod…", "a".repeat(12)))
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
        guides: None,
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

/// The facts row says the guide's name when the primary has the only one,
/// and how many root guides there are otherwise.
#[test]
fn the_facts_row_counts_more_than_one_root_guide() {
    let facts = |guide: &[&str]| {
        let welcome = Welcome {
            guide: guide.iter().map(ToString::to_string).collect(),
            branch: None,
            languages: Vec::new(),
            ..sample()
        };
        text(&welcome.lines(120)[3])
            .chars()
            .skip(21)
            .collect::<String>()
    };
    assert_eq!(facts(&["CLAUDE.md"]), "CLAUDE.md");
    assert_eq!(facts(&["CLAUDE.md", "/src/lib/AGENTS.md"]), "2 guides");
    assert_eq!(facts(&["/src/lib/AGENTS.md"]), "1 guide");
}

/// Whose guides count is the project's `guides:` setting: with `all` the
/// source folders' root guides are gathered with the primary's.
#[test]
fn the_guides_are_gathered_by_the_projects_scope() {
    let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(primary.path().join("AGENTS.md"), "p").unwrap();
    std::fs::write(source.path().join("AGENTS.md"), "s").unwrap();
    let guides = |scope| {
        let mut global = agent::Config::default();
        global.projects.push(agent::config::ProjectConfig {
            name: "lulu".to_string(),
            folders: vec![primary.path().to_path_buf(), source.path().to_path_buf()],
            guides: Some(scope),
        });
        let app = App::new_with_workspace_dirs(
            Some("openai:nemotron".parse().unwrap()),
            Arc::new(agent::Config::default()),
            Arc::new(global),
            None,
            Vec::new(),
            Arc::from(vec![
                primary.path().to_path_buf(),
                source.path().to_path_buf(),
            ]),
        );
        Welcome::gather(&app, Vec::new()).guide
    };
    assert_eq!(guides(agent::config::GuideScope::Primary), ["AGENTS.md"]);
    assert_eq!(guides(agent::config::GuideScope::All).len(), 2);
}
