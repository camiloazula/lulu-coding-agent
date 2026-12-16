//! A capability that panics outside its hooks: in `tools_generation`, read
//! before every turn, and in `provide`, read when a frontend asks for the
//! working set or the shell.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use capabilities_core::{
    CapabilityContext, ChangeEvent, ChangedFile, FileSides, Hooks, Provided, RevertPlan, Shell,
    ToolGate, ToolGates, WorkingSet, WorkingSetError,
};

use super::*;

/// What the double's resources and builds were asked, shared with the test.
#[derive(Default)]
struct Calls {
    generation_panics: AtomicBool,
    provide_panics: AtomicBool,
    shell_runs: AtomicUsize,
    working_set_reads: AtomicUsize,
    builds: AtomicUsize,
}

impl Calls {
    /// Sets off both panics.
    fn arm(&self) {
        self.arm_tools_generation();
        self.provide_panics.store(true, Ordering::SeqCst);
    }

    /// Sets off the panic in `tools_generation` only.
    fn arm_tools_generation(&self) {
        self.generation_panics.store(true, Ordering::SeqCst);
    }

    fn count(counter: &AtomicUsize) -> usize {
        counter.load(Ordering::SeqCst)
    }
}

/// Panics in `tools_generation` and `provide` once armed (`tools_generation`
/// alone with [`Calls::arm_tools_generation`]); until then its
/// generation is 7 and it offers a shell and a working set that count the
/// calls they get. It counts the builds that configure it, and its gate
/// allows every call, so a shell command reaches its shell.
struct PanicsWhenArmed {
    calls: Arc<Calls>,
}

impl capabilities_core::Capability for PanicsWhenArmed {
    fn name(&self) -> &'static str {
        "panics-when-armed"
    }

    fn tools_generation(&self) -> u64 {
        assert!(
            !self.calls.generation_panics.load(Ordering::SeqCst),
            "tools_generation blew up"
        );
        7
    }

    fn provide(&self, out: &mut Provided) {
        assert!(
            !self.calls.provide_panics.load(Ordering::SeqCst),
            "provide blew up"
        );
        out.provide::<dyn Shell>(Arc::new(CountingShell(Arc::clone(&self.calls))));
        out.provide::<dyn WorkingSet>(Arc::new(CountingWorkingSet(Arc::clone(&self.calls))));
    }

    fn configure(&self, _cfg: &config::Config) {
        self.calls.builds.fetch_add(1, Ordering::SeqCst);
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for PanicsWhenArmed {
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut serde_json::Value,
    ) -> ToolGate {
        ToolGate::Allow
    }
}

struct CountingShell(Arc<Calls>);

#[async_trait::async_trait]
impl Shell for CountingShell {
    async fn run(&self, _ctx: &CapabilityContext, _command: &str, _timeout_secs: u32) -> String {
        self.0.shell_runs.fetch_add(1, Ordering::SeqCst);
        "ran".to_string()
    }
}

/// Counts each read of its list; it keeps no record otherwise.
struct CountingWorkingSet(Arc<Calls>);

#[async_trait::async_trait]
impl WorkingSet for CountingWorkingSet {
    async fn changes(&self, _ctx: &CapabilityContext) -> Vec<ChangedFile> {
        self.0.working_set_reads.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }

    async fn sides(
        &self,
        _ctx: &CapabilityContext,
        _path: &str,
    ) -> Result<FileSides, WorkingSetError> {
        Err(WorkingSetError::NoRecord)
    }

    async fn revert_plan(
        &self,
        _ctx: &CapabilityContext,
        _path: &str,
    ) -> Result<RevertPlan, WorkingSetError> {
        Err(WorkingSetError::NoRecord)
    }

    async fn revert(&self, _ctx: &CapabilityContext, _path: &str) -> Result<(), WorkingSetError> {
        Err(WorkingSetError::NoRecord)
    }

    async fn subscribe(&self, _ctx: &CapabilityContext) -> mpsc::UnboundedReceiver<ChangeEvent> {
        mpsc::unbounded_channel().1
    }
}

/// An agent whose one capability panics once the returned calls are armed.
fn agent_with_a_capability_that_panics() -> (Agent, Arc<Calls>) {
    let calls = Arc::new(Calls::default());
    let agent = test_agent_with_capability(Arc::new(PanicsWhenArmed {
        calls: Arc::clone(&calls),
    }));
    (agent, calls)
}

async fn chat_until_idle(op_tx: &mpsc::Sender<AgentOp>, event_rx: &mut mpsc::Receiver<AgentEvent>) {
    op_tx
        .send(AgentOp::Chat {
            session_id: "s".to_string(),
            text: "hello".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match event_rx.recv().await {
                Some(AgentEvent::TurnIdle) => return,
                Some(_) => {}
                None => panic!("the agent ended: the panic was not caught"),
            }
        }
    })
    .await
    .expect("the turn settles");
}

/// A turn still runs, and the agent still answers, when a capability's
/// `tools_generation` panics: the panic is caught as a hook's is.
#[tokio::test]
async fn a_panicking_tools_generation_does_not_end_the_agent() {
    let (agent, calls) = agent_with_a_capability_that_panics();
    let (op_tx, mut event_rx, _agent_task) = agent.start();
    calls.arm();
    chat_until_idle(&op_tx, &mut event_rx).await;
}

/// A generation that cannot be read is not a new one: the bundle read 7 when
/// it was built, the capability's `tools_generation` panics after, and no
/// turn rebuilds it (a rebuild would configure the capability again).
#[tokio::test]
async fn an_unreadable_tools_generation_sets_off_no_rebuild() {
    let calls = Arc::new(Calls::default());
    let registry = Arc::new(capabilities_core::Registry::new());
    {
        let calls = Arc::clone(&calls);
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(PanicsWhenArmed {
                calls: Arc::clone(&calls),
            })
        });
    }
    let mut options = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    );
    options.registry = Some(registry);
    let bundle = build_bundle(options).expect("valid test bundle");
    assert_eq!(Calls::count(&calls.builds), 1);
    calls.arm_tools_generation();
    assert!(!bundle.tools_are_stale(), "a panicked read is not stale");
    let (op_tx, mut event_rx, _agent_task) = Agent::new(bundle).start();
    chat_until_idle(&op_tx, &mut event_rx).await;
    chat_until_idle(&op_tx, &mut event_rx).await;
    assert_eq!(Calls::count(&calls.builds), 1, "no turn rebuilt the bundle");
}

/// Asks for the shell to run `true`, and returns the agent's answer.
async fn run_shell(op_tx: &mpsc::Sender<AgentOp>) -> Result<String, crate::ShellError> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::RunShell {
            session_id: "s".into(),
            command: "true".into(),
            timeout_secs: 30,
            call_id: "shell-1".into(),
            reply,
        })
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), answer)
        .await
        .expect("the agent answers")
        .expect("the agent is still running: the panic was not caught")
}

/// Asks for the working set's list, and returns the agent's answer.
async fn working_set(op_tx: &mpsc::Sender<AgentOp>) -> Vec<ChangedFile> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::WorkingSet {
            session_id: "s".into(),
            reply,
        })
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), answer)
        .await
        .expect("the agent answers")
        .expect("the agent is still running: the panic was not caught")
}

/// Once a capability's `provide` panics, the shell and the working set it
/// offered before are not used: a shell command answers that there is no
/// shell, and runs nowhere; the working set's list is empty, and is not
/// read. The agent goes on.
#[tokio::test]
async fn a_panicking_provide_offers_no_shell_and_no_working_set() {
    let (agent, calls) = agent_with_a_capability_that_panics();
    let (op_tx, _event_rx, _agent_task) = agent.start();
    assert_eq!(run_shell(&op_tx).await, Ok("ran".to_string()));
    assert!(working_set(&op_tx).await.is_empty());
    assert_eq!(Calls::count(&calls.shell_runs), 1);
    assert_eq!(Calls::count(&calls.working_set_reads), 1);

    calls.arm();
    assert!(matches!(
        run_shell(&op_tx).await,
        Err(crate::ShellError::NoShell)
    ));
    assert!(working_set(&op_tx).await.is_empty());
    assert_eq!(Calls::count(&calls.shell_runs), 1, "the shell ran nothing");
    assert_eq!(
        Calls::count(&calls.working_set_reads),
        1,
        "the working set was not read"
    );
}
