//! Where a run's events go: [`Events`], the one sender every stage of the loop sends through.

use std::sync::Arc;

use futures::future::BoxFuture;
use tokio::sync::mpsc;

use super::{AgentError, RunEvent, TypedOutput};

/// Where a run's events go. A closed sink is ignored: the run ends by its own
/// rules, not because nobody listens.
///
/// Inside the loop the final output is JSON ([`RunEvent::FinalOutput`] of a
/// [`serde_json::Value`]): the caller's sink decodes it to the run's output
/// type as it passes, so the loop never names that type.
#[derive(Clone)]
pub(super) struct Events {
    sink: Arc<dyn RunSink>,
}

impl Events {
    /// The events of a run whose caller reads them as `RunEvent<O>` on `tx`.
    pub(super) fn new<O: TypedOutput>(tx: mpsc::Sender<RunEvent<O>>) -> Self {
        Self {
            sink: Arc::new(TypedSink(tx)),
        }
    }

    /// Send `event`, waiting for room; a sink nobody reads any more drops it.
    pub(super) async fn send(&self, event: RunEvent<serde_json::Value>) {
        self.sink.send(event).await;
    }
}

/// A sender of a run's events, whatever its output type.
trait RunSink: Send + Sync {
    fn send(&self, event: RunEvent<serde_json::Value>) -> BoxFuture<'_, ()>;
}

/// The caller's channel, typed by the run's output `O`.
struct TypedSink<O>(mpsc::Sender<RunEvent<O>>);

impl<O: TypedOutput> RunSink for TypedSink<O> {
    fn send(&self, event: RunEvent<serde_json::Value>) -> BoxFuture<'_, ()> {
        // The loop sends a final output only once it decoded as `O`
        // (`OutputSpec::check`), so this second decode succeeds; were it to
        // fail (a `Deserialize` that is not a function of its input), the
        // caller gets an `Error` event with that decode's text, as
        // `run_request`'s own decode of the output would fail; the journal
        // is not changed.
        let event = event.with_output(|value| match serde_json::from_value::<O>(value) {
            Ok(output) => RunEvent::FinalOutput(output),
            Err(error) => {
                RunEvent::Error(AgentError::OutputParse(format!("output parse: {error}")))
            }
        });
        Box::pin(async move {
            let _ = self.0.send(event).await;
        })
    }
}
