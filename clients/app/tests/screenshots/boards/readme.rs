//! The README's board: a finished session on a local model, its diff in the
//! review pane, under two projects anyone can read. It is written and not
//! compared: `docs/screenshots/app-dark.png` and `app-light.png` are copies.
//!
//! To regenerate them, on macOS,
//! `cargo test -p lulu-app --test screenshots -- readme` writes
//! `target/screenshots/app-readme-dark.png` and `app-readme-light.png`: copy
//! them to `docs/screenshots/app-dark.png` and `app-light.png`.

use super::*;

use agent::ProviderName;
use lulu_app::notify::Recorder;
use lulu_app::views::Shell;
use lulu_app::window_state::WindowState;

use crate::sessions::{folder, saved};

const STATUS_BEFORE: &str = "pub struct StatusArgs {\n    /// Include stopped services.\n    #[arg(long)]\n    all: bool,\n}\n\npub fn run(args: StatusArgs) -> Result<()> {\n    let report = collect(args.all)?;\n    print_table(&report);\n    Ok(())\n}\n";
const STATUS_AFTER: &str = "pub struct StatusArgs {\n    /// Include stopped services.\n    #[arg(long)]\n    all: bool,\n    /// Print the report as JSON.\n    #[arg(long)]\n    json: bool,\n}\n\npub fn run(args: StatusArgs) -> Result<()> {\n    let report = collect(args.all)?;\n    if args.json {\n        let json = report.to_json()?;\n        println!(\"{json}\");\n    } else {\n        print_table(&report);\n    }\n    Ok(())\n}\n";
const TESTS_BEFORE: &str = "#[test]\nfn status_prints_a_table() {\n    let out = status(&[]);\n    assert!(out.starts_with(\"SERVICE\"));\n}\n";
const TESTS_AFTER: &str = "#[test]\nfn status_prints_a_table() {\n    let out = status(&[]);\n    assert!(out.starts_with(\"SERVICE\"));\n}\n\n#[test]\nfn status_prints_json() {\n    let out = status(&[\"--json\"]);\n    let report: Report = serde_json::from_str(&out).unwrap();\n    assert!(!report.services.is_empty());\n}\n";

/// The README's first picture: an earlier question, then a change made, tested
/// and reviewed on the Changes tab, with a local provider that works.
pub(crate) fn readme_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, session_view) = local_window(&mut cx);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("How does the status command collect its report?", cx);
        });
    });
    play(&mut cx, handle, &session_view, the_question());
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.begin_turn("Add a --json flag to the status command", cx);
        });
    });
    play(&mut cx, handle, &session_view, the_change());
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_changes(
                vec![
                    changed("src/status.rs", 9, 1),
                    changed("tests/status.rs", 7, 0),
                ],
                cx,
            );
            session_view.set_sides(
                &agent::capabilities_core::FileSides {
                    path: "src/status.rs".to_string(),
                    base: Some(STATUS_BEFORE.as_bytes().to_vec()),
                    current: Some(STATUS_AFTER.as_bytes().to_vec()),
                    outside: agent::capabilities_core::Outside::default(),
                },
                cx,
            );
        });
    });
    render_twice(&mut cx, handle);
    click_on(&mut cx, handle, "files-changed");
    crate::composer::park_pointer(&mut cx, handle.into());
    render_twice(&mut cx, handle);
    the_session_is_healthy(&mut cx, handle, &session_view);
    capture(
        &mut cx,
        handle,
        out,
        if dark {
            "app-readme-dark"
        } else {
            "app-readme-light"
        },
    );
}

/// The diff is open beside the answer and nothing on screen says something is
/// wrong or waits on you.
fn the_session_is_healthy(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
) {
    assert_eq!(value_of(cx, handle, "tab-changes"), "2");
    assert_eq!(value_of(cx, handle, ("change", 0usize)), "M +9 −1");
    assert_eq!(value_of(cx, handle, ("change", 1usize)), "M +7 −0");
    assert!(has(cx, handle, ("pane-diff", 0usize)), "the diff is open");
    assert!(!has(cx, handle, ("pane-diff", 1usize)));
    for group in [0_usize, 1] {
        assert!(has(cx, handle, ("group", group)), "two projects");
    }
    assert!(!has(cx, handle, ("needs-session", 0_usize)));
    assert!(has(cx, handle, "fact-provider"));
    assert!(!has(cx, handle, "fact-provider-alert"), "no warning");
    cx.update(|cx| {
        let facts = &session_view.read(cx).facts;
        let ollama = ProviderName::new("ollama").unwrap();
        assert_eq!(facts.provider(), Some(&ollama));
        assert!(facts.provider_problem(&ollama).is_none());
        assert_eq!(facts.percent(), Some(9));
    });
}

/// A window over one session on a local Ollama, in front and listed under the
/// first of two projects.
fn local_window(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    let config: agent::Config = serde_json::from_value(json!({
        "model": {"provider": "ollama", "id": "qwen3-coder:30b"},
        "providers": {
            "ollama": {"protocol": "openai-compatible", "base_url": "http://127.0.0.1:11434/v1"}
        }
    }))
    .unwrap();
    let model = config.model.clone();
    let facts = Facts::new(config, model);
    let (service, recipes) = (folder("service-cli"), folder("recipe-box"));
    // The files the second answer names, so that they are links.
    for file in ["src/status.rs", "tests/status.rs"] {
        let path = service.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let mut made = None;
    let handle = cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let session_view = cx.new(|cx| {
                let mut session_view =
                    SessionView::new(None, None, facts, service.clone(), window, cx);
                session_view.hold_clock_still();
                session_view.set_sessions(Vec::new(), Some("s-json".to_string()));
                session_view
            });
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(None, WindowState::default(), window, cx);
                shell.hold_clock_still();
                shell.set_poster(Box::new(Recorder::default()));
                shell.set_saved(
                    &service,
                    saved(&[
                        ("s-json", "Add --json to status", "just now"),
                        ("s-retry", "Retry failed health checks", "yesterday"),
                        ("s-config", "Read settings from TOML", "2d ago"),
                    ]),
                    Some("main".to_string()),
                );
                shell.set_saved(
                    &recipes,
                    saved(&[
                        ("s-search", "Search recipes by ingredient", "3h ago"),
                        ("s-dates", "Fix dates on shared links", "3d ago"),
                    ]),
                    Some("main".to_string()),
                );
                shell.adopt(session_view.clone(), service.clone(), window, cx);
                shell
            });
            made = Some((session_view, shell.clone()));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .unwrap();
    let (session_view, shell) = made.unwrap();
    // In front, so that the finished turn does not wait on you.
    cx.update(|cx| shell.update(cx, |shell, cx| shell.set_active(true, cx)));
    render_twice(cx, handle);
    (handle, session_view)
}

fn the_question() -> Vec<Beat> {
    vec![
        Beat::Events(vec![read("a1", "src/status.rs")]),
        wait(30),
        Beat::Events(vec![read_end("a1", 24)]),
        Beat::Events(vec![text("Now the report it builds.\n\n")]),
        Beat::Events(vec![read("a2", "src/report.rs")]),
        wait(30),
        Beat::Events(vec![read_end("a2", 68)]),
        wait(4_100),
        Beat::Events(vec![text(
            "`collect` in `src/report.rs` checks each service and returns a `Report`:\n\n```rust\n#[derive(Serialize)]\npub struct Report {\n    pub services: Vec<Service>,\n    pub checked_at: DateTime<Utc>,\n}\n```\n\n`print_table` then draws one row per service.",
        )]),
        Beat::Events(done(2_100, 96)),
    ]
}

fn the_change() -> Vec<Beat> {
    vec![
        Beat::Events(vec![thought("The report can be serialized as it is. ")]),
        wait(2_300),
        Beat::Events(vec![read("b1", "src/status.rs")]),
        wait(12),
        Beat::Events(vec![read_end("b1", 24)]),
        Beat::Events(vec![edit("b2", "src/status.rs")]),
        wait(31),
        Beat::Events(vec![edit_end(
            "b2",
            "src/status.rs",
            STATUS_BEFORE,
            STATUS_AFTER,
        )]),
        Beat::Events(vec![edit("b3", "tests/status.rs")]),
        wait(28),
        Beat::Events(vec![edit_end(
            "b3",
            "tests/status.rs",
            TESTS_BEFORE,
            TESTS_AFTER,
        )]),
        Beat::Events(vec![run("b4", "cargo test --test status")]),
        wait(6_400),
        Beat::Events(vec![run_end("b4")]),
        Beat::Events(vec![
            text("`status --json` now prints the report as JSON. The table is still the default.\n\n"),
            text("- `src/status.rs` adds the flag and serializes the same `Report`.\n"),
            text("- `tests/status.rs` checks that the output parses, and both tests pass."),
        ]),
        wait(1_400),
        Beat::Events(vec![AgentEvent::ContextUsage {
            used_tokens: 12_400,
            window_tokens: 128_000,
            split: agent::ContextSplit {
                system: 1_400,
                tools: 3_600,
                messages: 7_400,
            },
        }]),
        Beat::Events(done(6_100, 312)),
    ]
}
