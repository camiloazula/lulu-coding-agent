//! The scenes the screens are drawn from: a turn's states, the sheets' configs, the limits.

use super::*;

/// Three providers: a local server with no key, and two cloud ones with theirs
/// (held in memory, as the keyring would hand them over).
pub(super) fn providers_cfg() -> Config {
    let mut cfg = Config {
        model: Some("Work OpenAI:gpt-5.5".parse().expect("a model reference")),
        ..Config::default()
    };
    for (name, base_url) in [
        ("Local Ollama", "http://localhost:11434/v1"),
        ("Groq", "https://api.groq.com/openai/v1"),
        ("Work OpenAI", "https://api.openai.com/v1"),
    ] {
        cfg.providers.insert(
            agent::ProviderName::new(name).expect("a provider name"),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some(base_url.to_string()),
                ..Default::default()
            },
        );
    }
    for name in ["Groq", "Work OpenAI"] {
        cfg.set_resolved_key(
            &agent::ProviderName::new(name).expect("a provider name"),
            Some("sk-test".to_string().into()),
        );
    }
    cfg
}

/// The answer and footer the sheet mockups show above the input.
pub(super) fn the_last_answer() -> Vec<TurnBlock> {
    vec![
        TurnBlock::Text {
            text: "Added a line for `--json` to `lulu status --help`.".to_string(),
        },
        TurnBlock::Stats {
            in_tok: 2_000,
            out_tok: 64,
            elapsed_ms: 1_100,
            work: agent::turn::Tally::default(),
        },
    ]
}

/// An idle session on `cfg` after a turn, 47% of its context used.
pub(super) fn after_a_turn(cfg: Config) -> App {
    // With no provider configured, the model's own provider declares the levels
    // lulu then backs (#356): the status line shows an effort
    // only for levels it can. A config that lists providers of its own
    // (the Providers screens) is left as it is, and the model's provider, which
    // it does not list, declares none.
    let mut cfg = cfg;
    if cfg.providers.is_empty() {
        cfg.providers
            .entry(agent::ProviderName::openai())
            .or_default()
            .effort_levels = Some(crate::app::test_effort_levels());
    }
    // The screens show the mode that asks, unless a screen chose another.
    if capability_permission::PermissionConfigExt::permission_mode(&cfg).is_none() {
        capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, "manual");
    }
    let cfg = std::sync::Arc::new(with_openai_key(cfg));
    let mut app = App::new(
        Some("openai:nemotron-3.5-lightning".parse().unwrap()),
        std::sync::Arc::clone(&cfg),
        cfg,
        None,
        Vec::new(),
    );
    app.turn.context_window_tokens = 100_000;
    app.turn.context_used_tokens = 47_000;
    app.conversation.transcript.pending_blocks = the_last_answer();
    app
}

/// `status.rs` from line 38, before and after its `print_table` line became
/// `new`.
fn status_rs(new: &str) -> (String, String) {
    let mut before = (1..=37)
        .map(|at| format!("// line {at}\n"))
        .collect::<Vec<_>>()
        .concat();
    before.push_str(
        "pub fn run(args: &StatusArgs) -> anyhow::Result<()> {\n\
         \x20   let report = collect(args.all)?;\n\
         \x20   print_table(&report);\n\
         \x20   Ok(())\n\
         }\n",
    );
    let after = before.replace("    print_table(&report);\n", new);
    (before, after)
}

/// A finished edit of `path` from `before` to `after`, in `ms`.
fn edit(path: &str, (before, after): (String, String), ms: u64) -> TurnBlock {
    let result = serde_json::json!({
        "code": "ok",
        "data": { "path": path, "before": before, "after": after },
    });
    step(
        "edit",
        serde_json::json!({ "path": path }),
        Some(&result.to_string()),
        ms,
    )
}

/// The working mockup on a terminal of `size`: your message, the thought,
/// the steps (at the full size three more reads, folded, and the answer so
/// far), the edit, then the run going for 4s over the live line, 14s into
/// the turn, and at the full size your next message typed. The narrow
/// screen's edit is one line, so its 24 rows keep your message on screen.
pub(super) fn working(size: Size) -> App {
    let status = "clients/cli/src/slash/status.rs";
    let new = if size == FULL {
        "    if args.json {\n\
         \x20       println!(\"{}\", serde_json::to_string_pretty(&report)?);\n\
         \x20   } else {\n\
         \x20       print_table(&report);\n\
         \x20   }\n"
    } else {
        "    print_report(&report, args.json)?;\n"
    };
    let mut app = on_model(42);
    app.start_stream();
    let search = r#"{"code":"ok","summary":"","data":{"count":4,"truncated":false}}"#;
    app.conversation.transcript.pending_blocks = vec![
        message(
            "Add a --json flag to the status command. Keep the table as the default \
             output, and cover it with a test.",
        ),
        TurnBlock::Thinking {
            text: "The table printer is called unconditionally.".to_string(),
            elapsed_ms: Some(3_000),
        },
        read(status, 112, 12),
        step(
            "text_search",
            serde_json::json!({ "pattern": "print_table", "path": "clients/" }),
            Some(search),
            8,
        ),
    ];
    if size == FULL {
        app.conversation.transcript.pending_blocks.extend([
            read("clients/cli/src/slash/mod.rs", 40, 10),
            read("clients/cli/src/main.rs", 900, 11),
            read("clients/cli/src/app/mod.rs", 380, 10),
            TurnBlock::Text {
                text: "`run` always calls `print_table`, so I'll branch on a new `json` flag."
                    .to_string(),
            },
        ]);
    }
    app.conversation
        .transcript
        .pending_blocks
        .push(edit(status, status_rs(new), 40));
    app.conversation.transcript.active_block = Some(TurnBlock::ToolCall {
        label: crate::registration::label_of(
            "bash",
            &serde_json::json!({ "command": "cargo test -p lulu status" }),
        ),
        call_id: "run".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test -p lulu status" }),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    });
    app.turn.stream_out_tokens = 3_100;
    // A step runs: the live line says so, as the step's `ToolStart` set it.
    app.turn.phase = crate::app::Phase::Running;
    app.rest_the_light();
    if size == FULL {
        set_input(&mut app, "also mention it in --help");
    }
    app
}

/// The done mockup: the run, the answer with its list and footer, your
/// follow-up, its edit, the answer and footer; the input empty.
pub(super) fn done() -> App {
    let mut app = on_model(47);
    app.start_stream();
    let main = |lines: &str| {
        let head = (1..=87)
            .map(|at| format!("// line {at}\n"))
            .collect::<Vec<_>>()
            .concat();
        format!("{head}{lines}    json: bool,\n")
    };
    app.conversation.transcript.pending_blocks = vec![
        step(
            "bash",
            serde_json::json!({ "command": "cargo test -p lulu status" }),
            Some(r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"output":"ok"}}"#),
            6_200,
        ),
        TurnBlock::Text {
            text: "**Done.** `lulu status --json` prints the report as JSON; the table stays \
                   the default.\n\n\
                   - Added a `json` flag to `StatusArgs`\n\
                   - New test `status_json_prints_valid_json`, and the suite passes"
                .to_string(),
        },
        TurnBlock::Stats {
            in_tok: 1_800,
            out_tok: 312,
            elapsed_ms: 5_400,
            work: agent::turn::Tally {
                steps: 1,
                ..agent::turn::Tally::default()
            },
        },
        message("also mention it in --help"),
        edit(
            "clients/cli/src/main.rs",
            (
                main(""),
                main("    /// Print the report as JSON instead of a table.\n    #[arg(long)]\n"),
            ),
            18,
        ),
    ];
    app.conversation
        .transcript
        .pending_blocks
        .extend(the_last_answer());
    // Its footer says the edit it made, as the reducer counts it.
    if let Some(TurnBlock::Stats { work, .. }) =
        app.conversation.transcript.pending_blocks.last_mut()
    {
        *work = agent::turn::Tally {
            steps: 1,
            added: 2,
            removed: 0,
        };
    }
    app.finish_stream();
    app
}

/// The approval mockup: the turn so far, then the card asking to run the
/// tests.
pub(super) fn approval() -> App {
    let mut app = question_tests::asking(question_tests::run_tests());
    // The run waits on the card: the live line says it runs.
    app.turn.phase = crate::app::Phase::Running;
    app.rest_the_light();
    app.turn.context_used_tokens = 31_000;
    app.conversation.transcript.pending_blocks = vec![
        message("Run the status tests and fix anything that fails."),
        read("clients/cli/src/slash/status.rs", 112, 12),
        step(
            "text_search",
            serde_json::json!({ "pattern": "status", "path": "clients/cli/tests/" }),
            Some(r#"{"code":"ok","summary":"","data":{"count":2,"truncated":false}}"#),
            6,
        ),
        TurnBlock::Text {
            text: "The status tests live in `slash/tests.rs`. I'll run them first.".to_string(),
        },
    ];
    app
}

/// The shell card over the aside mockup's running turn: `!cargo test` ended
/// while it ran, so it waits in the card with its output's last rows rather
/// than landing between the agent's steps (§9.18).
pub(super) fn shell() -> App {
    let mut app = aside();
    app.dismiss_aside();
    let log: String = (1..=30)
        .map(|n| format!("test status::case_{n:02} ... ok\n"))
        .chain(std::iter::once(
            "test result: FAILED. 29 passed; 1 failed".to_string(),
        ))
        .collect();
    app.shell_run_finished(crate::turn::local_tool_block(
        crate::turn::step::LOCAL_RUN,
        serde_json::json!({ "value": "cargo test -p lulu status" }),
        ToolStatus::Error,
        format!("exit 101: {log}"),
        Some(6_200),
    ));
    app
}

/// The typed screen (§9.1): your message as the input drew it, with a path, a
/// paste chip and an image chip; an aside asked with a chip; and a `!cmd`
/// being typed, in red.
pub(super) fn typed() -> App {
    let mut app = after_a_turn(model_cfg());
    app.conversation.transcript.pending_blocks.insert(
        0,
        message(
            "fix the failing case in @clients/cli/src/slash/status.rs: \
             [Pasted text #1 · 212 lines] and [Image #2]",
        ),
    );
    let id = app.open_aside("is [Pasted text #3 · 40 lines] the same bug?");
    app.settle_aside(
        id,
        Ok("Yes: both traces end in `print_table`, called with no report.".to_string()),
    );
    type_text(&mut app, "!cargo test -p lulu status");
    app
}

/// The aside mockup: a turn running, and a side question answered above the
/// input without touching it (§9.17).
pub(super) fn aside() -> App {
    let mut app = on_model(42);
    app.start_stream();
    let search = r#"{"code":"ok","summary":"","data":{"count":4,"truncated":false}}"#;
    app.conversation.transcript.pending_blocks = vec![
        message(
            "Add a --json flag to the status command. Keep the table as the default \
             output, and cover it with a test.",
        ),
        read("clients/cli/src/slash/status.rs", 112, 12),
        step(
            "text_search",
            serde_json::json!({ "pattern": "print_table", "path": "clients/" }),
            Some(search),
            8,
        ),
        TurnBlock::Text {
            text: "`run` always calls `print_table`, so I'll branch on a new `json` flag."
                .to_string(),
        },
    ];
    app.conversation.transcript.active_block = Some(TurnBlock::ToolCall {
        label: crate::registration::label_of(
            "bash",
            &serde_json::json!({ "command": "cargo test -p lulu status" }),
        ),
        call_id: "run".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test -p lulu status" }),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    });
    app.turn.stream_out_tokens = 3_100;
    // A step runs: the live line says so, as the step's `ToolStart` set it.
    app.turn.phase = crate::app::Phase::Running;
    app.rest_the_light();
    let id = app.open_aside("what does --no-verify do?");
    app.settle_aside(
        id,
        Ok(
            "It skips the pre-commit and commit-msg hooks, so a commit goes through \
            even when a check would have failed. Use it when a hook is broken, not to \
            get past one that is right."
                .to_string(),
        ),
    );
    app
}

/// The form mockup: Settings › Integrations › MCP server github, its
/// startup timeout being edited.
pub(super) fn form() -> App {
    let mut app = after_a_turn(model_cfg());
    app.panel = integrations(&app.settings.config, "mcp");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    app.panel
        .sheet_mut()
        .expect("the server's form")
        .set_focus("startup");
    press(&mut app, KeyCode::Enter);
    app
}

/// The states mockup: the problem states and notices, then the delete
/// confirmation card, with your next message typed; bypass and effort high
/// for this session.
pub(super) fn states() -> App {
    let mut app = on_model(18);
    app.session_id = Some("s-1".to_string());
    app.session_setting_changed("s-1", "mode", "bypass");
    app.session_setting_changed("s-1", agent::EFFORT_SETTING, "high");
    app.conversation.transcript.pending_blocks = states_blocks();
    app.confirmation = Some(crate::app::Confirmation {
        question: "Delete session 3fa2c1".to_string(),
        detail: "Turns end early: the model announces a tool call".to_string(),
        action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
    });
    set_input(&mut app, "and what would it cost to add tavily");
    app
}

/// The facts each limits screen shows: what `/model` would read for an
/// engine that reported its window, one named in config with a configured
/// window, and an endpoint not yet known.
pub(super) fn limits_facts(screen: Screen) -> agent::model_facts::ModelFacts {
    use agent::model::{Engine, Limit, LimitSource, ModelLimits};
    use agent::model_facts::{EngineFound, ModelFacts};
    let facts = |engine, limits: ModelLimits, knob| {
        let plan = agent::capabilities_core::budget::WindowPlan::compute(
            &limits,
            &agent::model::EngineProfile::UNKNOWN,
        );
        ModelFacts {
            engine,
            limits,
            input_budget: plan.is_bounded().then_some(plan.usable_input),
            plan,
            knob,
        }
    };
    match screen {
        Screen::LimitsDetected => facts(
            EngineFound::Detected(Engine::Omlx),
            ModelLimits::with_window(262_144, LimitSource::Engine),
            agent::providers::engine::window_knob(Engine::Omlx),
        ),
        Screen::LimitsBelowTraining => facts(
            EngineFound::Detected(Engine::Ollama),
            ModelLimits {
                training_max: Some(262_144),
                ..ModelLimits::with_window(32_768, LimitSource::Engine)
            },
            agent::providers::engine::window_knob(Engine::Ollama),
        ),
        Screen::LimitsConfigured => facts(
            EngineFound::Configured(Engine::Ollama),
            ModelLimits {
                output_cap: Some(Limit::new(4_096, LimitSource::Configured)),
                ..ModelLimits::with_window(16_384, LimitSource::Configured)
            },
            None,
        ),
        _ => facts(EngineFound::NotDetected, ModelLimits::UNKNOWN, None),
    }
}
