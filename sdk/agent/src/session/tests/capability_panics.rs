//! A capability that panics outside its hooks: in `tools_generation`, read
//! before every turn, and in `provide`, read when a frontend asks for the
//! working set or the shell.

use std::sync::atomic::AtomicBool;

use super::*;

/// Panics in `tools_generation` and `provide` once `armed`; until then it is
/// a capability with no tools and nothing to offer.
struct PanicsWhenArmed {
    armed: Arc<AtomicBool>,
}

impl PanicsWhenArmed {
    fn armed(&self) -> bool {
        self.armed.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl capabilities_core::Capability for PanicsWhenArmed {
    fn name(&self) -> &'static str {
        "panics-when-armed"
    }

    fn tools_generation(&self) -> u64 {
        assert!(!self.armed(), "tools_generation blew up");
        0
    }

    fn provide(&self, _out: &mut capabilities_core::Provided) {
        assert!(!self.armed(), "provide blew up");
    }
}

/// An agent whose one capability panics once the returned switch is set.
fn agent_with_a_capability_that_panics() -> (Agent, Arc<AtomicBool>) {
    let armed = Arc::new(AtomicBool::new(false));
    let agent = test_agent_with_capability(Arc::new(PanicsWhenArmed {
        armed: Arc::clone(&armed),
    }));
    (agent, armed)
}

/// A turn still runs, and the agent still answers, when a capability's
/// `tools_generation` panics: the panic is caught as a hook's is.
#[tokio::test]
async fn a_panicking_tools_generation_does_not_end_the_agent() {
    let (agent, armed) = agent_with_a_capability_that_panics();
    let (op_tx, mut event_rx, _agent_task) = agent.start();
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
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

/// Asking for the working set's changes while a capability's `provide`
/// panics answers that no record is kept, and the agent goes on.
#[tokio::test]
async fn a_panicking_provide_does_not_end_the_agent() {
    let (agent, armed) = agent_with_a_capability_that_panics();
    let (op_tx, _event_rx, _agent_task) = agent.start();
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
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
    let answer = tokio::time::timeout(std::time::Duration::from_secs(5), answer)
        .await
        .expect("the agent answers")
        .expect("the agent is still running: the panic was not caught");
    assert!(matches!(answer, Err(crate::ShellError::NoShell)));
}
