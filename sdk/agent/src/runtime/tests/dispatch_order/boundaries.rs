//! Dispatch tests of session boundaries: every capability told, concurrent, bounded.

use super::*;
use capabilities_core::{Hooks, Lifecycle};

/// A capability that records what the dispatcher told it at each boundary.
struct BoundaryLog(Arc<HookMutex<Vec<String>>>);

#[async_trait::async_trait]
impl Capability for BoundaryLog {
    fn name(&self) -> &'static str {
        "boundary-log"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl Lifecycle for BoundaryLog {
    async fn reset_session(&self, source: SessionSource) {
        self.0
            .lock()
            .expect("log lock")
            .push(format!("start:{source:?}"));
    }
    async fn shutdown(&self, reason: capabilities_core::SessionEndReason) {
        self.0
            .lock()
            .expect("log lock")
            .push(format!("end:{reason:?}"));
    }
}

#[tokio::test]
async fn a_boundary_tells_every_capability_its_source_and_reason() {
    let log: Log = Arc::default();
    let set = CapabilitySet::from(vec![
        Arc::new(BoundaryLog(log.clone())) as Arc<dyn Capability>
    ]);
    set.reset_session(SessionSource::Resume).await;
    set.reset_session(SessionSource::New).await;
    for boundary in [
        ShutdownBoundary::AgentShutdown,
        ShutdownBoundary::BundleRebuild,
        ShutdownBoundary::CancelledBuild,
        ShutdownBoundary::StartupCleanup,
        ShutdownBoundary::FrontendCleanup,
        ShutdownBoundary::Aside,
    ] {
        set.shutdown(boundary).await;
    }
    assert_eq!(
        *log.lock().expect("log lock"),
        vec![
            "start:Resume",
            "start:New",
            "end:AgentShutdown",
            "end:BundleRebuild",
            "end:AgentShutdown",
            "end:AgentShutdown",
            "end:AgentShutdown",
            "end:AgentShutdown",
        ],
        "only a rebuild that retires a capability is a rebuild; a cancelled \
         build is retired as the agent shuts down"
    );
}

/// Session-boundary behaviours for the fan-out tests.
enum Boundary {
    Hang,
    Panic,
    Rendezvous(Arc<tokio::sync::Barrier>, Arc<AtomicBool>),
}

struct BoundaryCap(Boundary);

impl BoundaryCap {
    async fn act(&self) {
        match &self.0 {
            Boundary::Hang => std::future::pending::<()>().await,
            Boundary::Panic => panic!("boom"),
            Boundary::Rendezvous(barrier, done) => {
                barrier.wait().await;
                done.store(true, HookOrdering::SeqCst);
            }
        }
    }
}

#[async_trait::async_trait]
impl Capability for BoundaryCap {
    fn name(&self) -> &'static str {
        "boundary"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl Lifecycle for BoundaryCap {
    async fn reset_session(&self, _source: SessionSource) {
        self.act().await;
    }
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.act().await;
    }
}

/// A hanging capability, a panicking one, and two that only finish if they
/// run at the same time (they meet at a barrier). Sequential dispatch would
/// time the first of the pair out; concurrent dispatch completes both.
fn boundary_set() -> (CapabilitySet, [Arc<AtomicBool>; 2]) {
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let done = [
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    ];
    let set = CapabilitySet::from(vec![
        Arc::new(BoundaryCap(Boundary::Hang)) as Arc<dyn Capability>,
        Arc::new(BoundaryCap(Boundary::Rendezvous(
            barrier.clone(),
            done[0].clone(),
        ))),
        Arc::new(BoundaryCap(Boundary::Panic)),
        Arc::new(BoundaryCap(Boundary::Rendezvous(barrier, done[1].clone()))),
    ]);
    (set, done)
}

const BOUNDARY_TEST_TIMEOUT: Duration = Duration::from_millis(200);

#[tokio::test]
async fn reset_session_is_concurrent_bounded_and_panic_isolated() {
    let (set, done) = boundary_set();
    tokio::time::timeout(
        Duration::from_secs(5),
        set.reset_session_with_timeout(SessionSource::New, BOUNDARY_TEST_TIMEOUT),
    )
    .await
    .expect("a hanging capability must not wedge the boundary");
    assert!(done.iter().all(|flag| flag.load(HookOrdering::SeqCst)));
}

#[tokio::test]
async fn shutdown_is_concurrent_bounded_and_panic_isolated() {
    let (set, done) = boundary_set();
    tokio::time::timeout(
        Duration::from_secs(5),
        set.shutdown_with_timeout(ShutdownBoundary::AgentShutdown, BOUNDARY_TEST_TIMEOUT),
    )
    .await
    .expect("a hanging capability must not wedge shutdown");
    assert!(done.iter().all(|flag| flag.load(HookOrdering::SeqCst)));
}
