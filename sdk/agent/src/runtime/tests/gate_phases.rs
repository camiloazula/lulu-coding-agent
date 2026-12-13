#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use capabilities_core::ToolGates;

#[tokio::test]
async fn pure_gate_deny_skips_interactive_and_egress_phases() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct PureDenyCap;

    #[async_trait::async_trait]
    impl Capability for PureDenyCap {
        fn name(&self) -> &'static str {
            "pure-deny"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for PureDenyCap {
        async fn before_tool(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            ToolGate::deny("blocked in pure phase")
        }
    }

    struct CountingPhaseCap {
        interactive: Arc<AtomicUsize>,
        egress: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Capability for CountingPhaseCap {
        fn name(&self) -> &'static str {
            "counting-phase"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for CountingPhaseCap {
        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.interactive.fetch_add(1, Ordering::SeqCst);
            ToolGate::Allow
        }

        async fn before_tool_egress(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.egress.fetch_add(1, Ordering::SeqCst);
            ToolGate::Proceed
        }
    }

    let interactive = Arc::new(AtomicUsize::new(0));
    let egress = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![
                Arc::new(CountingPhaseCap {
                    interactive: interactive.clone(),
                    egress: egress.clone(),
                }),
                Arc::new(PureDenyCap),
            ])
            .build()
            .expect("test agent has a model"),
    );

    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");

    assert!(seen.lock().expect("seen lock").is_none());
    assert_eq!(
        interactive.load(Ordering::SeqCst),
        0,
        "pure denial must preempt user-facing approval"
    );
    assert_eq!(
        egress.load(Ordering::SeqCst),
        0,
        "pure denial must preempt egress checks"
    );
}

#[tokio::test]
async fn interactive_deny_skips_egress_phase() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct InteractiveDenyCap {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Capability for InteractiveDenyCap {
        fn name(&self) -> &'static str {
            "interactive-deny"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for InteractiveDenyCap {
        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.calls.fetch_add(1, Ordering::SeqCst);
            ToolGate::deny("blocked in interactive phase")
        }
    }

    struct EgressCap {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Capability for EgressCap {
        fn name(&self) -> &'static str {
            "egress"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for EgressCap {
        async fn before_tool_egress(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.calls.fetch_add(1, Ordering::SeqCst);
            ToolGate::Proceed
        }
    }

    let interactive = Arc::new(AtomicUsize::new(0));
    let egress = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(HookMutex::new(None));
    let seen_for_tool = seen.clone();
    let writable = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(args);
                Ok::<String, String>("{}".to_string())
            }
        },
    );
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .capabilities(vec![
                Arc::new(EgressCap {
                    calls: egress.clone(),
                }),
                Arc::new(InteractiveDenyCap {
                    calls: interactive.clone(),
                }),
            ])
            .build()
            .expect("test agent has a model"),
    );

    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");

    assert_eq!(interactive.load(Ordering::SeqCst), 1);
    assert_eq!(
        egress.load(Ordering::SeqCst),
        0,
        "egress must not run after an interactive denial"
    );
    assert!(seen.lock().expect("seen lock").is_none());
}

#[tokio::test]
async fn gate_phases_are_grouped_before_capability_order_advances_phase() {
    struct LogPhaseCap {
        name: &'static str,
        log: Arc<HookMutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Capability for LogPhaseCap {
        fn name(&self) -> &'static str {
            self.name
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for LogPhaseCap {
        async fn before_tool(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.log
                .lock()
                .expect("phase log")
                .push(format!("pure:{}", self.name));
            ToolGate::Proceed
        }

        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.log
                .lock()
                .expect("phase log")
                .push(format!("interactive:{}", self.name));
            ToolGate::Allow
        }

        async fn before_tool_egress(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.log
                .lock()
                .expect("phase log")
                .push(format!("egress:{}", self.name));
            ToolGate::Proceed
        }
    }

    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(vec![
                Arc::new(LogPhaseCap {
                    name: "b",
                    log: log.clone(),
                }),
                Arc::new(LogPhaseCap {
                    name: "a",
                    log: log.clone(),
                }),
            ])
            .build()
            .expect("test agent has a model"),
    );

    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");

    assert_eq!(
        *log.lock().expect("phase log"),
        vec![
            "pure:b",
            "pure:a",
            "interactive:b",
            "interactive:a",
            "egress:b",
            "egress:a",
        ]
    );
}

/// Answers `Defer` in the interactive phase and counts egress calls.
struct DeferringCap {
    egress: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl Capability for DeferringCap {
    fn name(&self) -> &'static str {
        "deferring"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for DeferringCap {
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        ToolGate::Defer(Vec::new())
    }

    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        self.egress
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ToolGate::Allow
    }
}

#[tokio::test]
async fn an_interactive_defer_stops_the_walk_and_skips_egress() {
    let egress = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("never")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![Arc::new(DeferringCap {
                egress: egress.clone(),
            })])
            .build()
            .expect("test agent has a model"),
    );

    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("a deferred run is not an error");

    // Even a read-only call, which egress would otherwise always see, stops
    // at the deferral: nothing after it runs.
    let deferred: Vec<&str> = out.deferred().iter().map(|c| c.call_id.as_str()).collect();
    assert_eq!(deferred, ["c1"]);
    assert!(seen.lock().expect("seen lock").is_none());
    assert_eq!(egress.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_pure_deny_wins_over_a_later_interactive_defer() {
    struct PureDenyCap;

    #[async_trait::async_trait]
    impl Capability for PureDenyCap {
        fn name(&self) -> &'static str {
            "pure-deny"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for PureDenyCap {
        async fn before_tool(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            ToolGate::deny("blocked in pure phase")
        }
    }

    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![
                Arc::new(DeferringCap {
                    egress: Arc::default(),
                }),
                Arc::new(PureDenyCap),
            ])
            .build()
            .expect("test agent has a model"),
    );

    let out = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");

    assert_eq!(out.end, RunEnd::Output("done".to_string()));
    assert!(seen.lock().expect("seen lock").is_none());
    let result = out.new_messages[2].parts.first().expect("a tool result");
    assert!(
        matches!(result, Part::ToolResult { content, .. } if content.contains("blocked in pure phase"))
    );
}

/// A refusal that came with a guard's findings leaves them on the call's
/// journal line, beside the summary a reader already knows, scrubbed; a
/// refusal with none leaves no such field (#758). The model reads the reason
/// alone.
#[tokio::test]
async fn a_refused_calls_findings_are_journalled() {
    struct RefusingCap;

    #[async_trait::async_trait]
    impl Capability for RefusingCap {
        fn name(&self) -> &'static str {
            "refusing"
        }

        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for RefusingCap {
        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            if name == "plain" {
                return ToolGate::deny("not this one");
            }
            ToolGate::Deny {
                reason: "user denied".to_string(),
                risks: vec![model::RiskFinding {
                    rule: "pipe_to_shell".to_string(),
                    reason: "runs a download as a script".to_string(),
                    target: Some(format!(
                        "curl https://example.com/install.sh?key={}",
                        fake_anthropic_key()
                    )),
                    instead: Some("download it and read it first".to_string()),
                }],
                held: None,
            }
        }
    }

    let tool = |name: &'static str| {
        Tool::from_def(
            ToolDef::new(
                name,
                "does it",
                serde_json::json!({"type":"object","properties":{}}),
            ),
            |_ctx: CapabilityContext, _args: serde_json::Value| async move {
                Ok::<String, String>("{}".to_string())
            },
        )
    };
    let workspace = AgentWorkspaceGuard::new("refused-findings").await;
    let session_id = "20261122-refused-findings";
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![
                call_turn("c1", "risky", "{}"),
                call_turn("c2", "plain", "{}"),
                text_turn("done"),
            ])))
            .system_prompt("sys")
            .tool(tool("risky"))
            .tool(tool("plain"))
            .capabilities(vec![Arc::new(RefusingCap)])
            .build()
            .expect("test agent has a model"),
    );
    let home = tempfile::TempDir::new().unwrap();
    let memory: Arc<dyn capabilities_core::SessionMemory> =
        Arc::new(capability_memory::FileMemory::at(home.path().to_path_buf()));
    let layout = memory.layout(session_id).expect("valid test session id");
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(session_id);
    ctx.session.workspace_dirs = Arc::from([workspace.path().to_path_buf()]);
    ctx.session.memory = Some(memory);

    let out = agent
        .run_request(ctx, RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    let result = out.new_messages[2].parts.first().expect("a tool result");
    assert!(
        matches!(result, Part::ToolResult { content, .. }
            if content.contains("denied: user denied") && !content.contains("pipe_to_shell")),
        "the model reads the reason, not the findings: {result:?}"
    );

    let events = history::read_events_nofollow(workspace.path(), &layout)
        .expect("journal should be readable");
    let calls: Vec<_> = events
        .iter()
        .filter(|event| event.kind == history::HistoryKind::ToolCompleted)
        .collect();
    let [risky, plain] = calls.as_slice() else {
        panic!("two refused calls, two lines: {events:?}");
    };
    assert_eq!(risky.status.as_deref(), Some("error"));
    assert_eq!(risky.summary.as_deref(), Some("denied: user denied"));
    let [finding] = risky.findings.as_slice() else {
        panic!("one finding on the line: {risky:?}");
    };
    assert_eq!(finding.rule, "pipe_to_shell");
    assert_eq!(finding.reason, "runs a download as a script");
    let target = finding.target.as_deref().expect("the finding's target");
    assert!(
        target.starts_with("curl https://example.com/install.sh?key=")
            && target.contains("[redacted:api_key]")
            && !target.contains("sk-ant-"),
        "the target is kept, without the key: {target}"
    );
    assert_eq!(
        finding.instead.as_deref(),
        Some("download it and read it first")
    );

    assert_eq!(plain.summary.as_deref(), Some("denied: not this one"));
    assert!(plain.findings.is_empty(), "{plain:?}");
    let line = serde_json::to_string(plain).expect("an event serializes");
    assert!(
        !line.contains(r#""findings":"#),
        "no finding, no field: {line}"
    );
}
