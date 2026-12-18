//! Reading the session's limits in the background: when the limits are read
//! again, how long a first turn waits for the reading, what a learned limit
//! belongs to, and the reading itself.

use model::ModelRef;
use tokio::sync::mpsc;

use super::ops::AgentOp;

/// The limits' readings the agent keeps between ops: the one in flight,
/// the first turn's wait for the load's, and the re-reads of a window that
/// is not settled.
pub(super) struct Readings {
    /// Generation and tracked task for optional model metadata discovery.
    /// Discovery never blocks construction; completion comes back through the
    /// normal op queue so only the live bundle may refresh context accounting.
    pub(super) generation: u64,
    pub(super) task: Option<tokio::task::JoinHandle<()>>,
    /// A load's reading was scheduled and no turn has started since: the next
    /// turn waits for it, a little (`await_first_reading`). Set only by
    /// [`Agent::schedule_model_metadata_preload`](super::Agent::schedule_model_metadata_preload),
    /// never by the re-read after a turn.
    pub(super) first_pending: bool,
    /// How long that wait may last ([`FIRST_READING_WAIT`]; tests shorten it).
    pub(super) first_wait: std::time::Duration,
    /// Re-reads in a row made only because the window is still unknown or
    /// a training maximum: after
    /// [`UNSETTLED_REREADS`] of them the window is left alone until the
    /// model or its settings change.
    pub(super) unsettled: u32,
}

/// How many turns in a row the limits are read again while the window stays
/// unknown or a training maximum, before they are left alone until the model
/// or its settings change: an engine that loads a model on its first request
/// names the window by then, and one that never does would cost a request
/// every turn.
pub(super) const UNSETTLED_REREADS: u32 = 3;

/// How long the first turn after a load waits for the load's reading of the
/// engine (what it is, its window, its effort levels) before it goes out as
/// it is: the bound of one adapter request (`ADAPTER_TIMEOUT`). The reading is
/// a few such requests in a row (the model list, detection's probes, the
/// limits), so a server slow to answer may outlast it; one that does not
/// answer costs a turn this much at most, once per load.
pub(super) const FIRST_READING_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What a learned memory limit belongs to: the server and model a request
/// goes to, and the settings it goes with.
pub(super) fn model_identity(
    model: &dyn model::Model,
) -> (
    Option<model::BackendProtocol>,
    String,
    String,
    model::ModelSettings,
) {
    (
        model.protocol(),
        model.endpoint().to_string(),
        model.name().to_string(),
        model.settings(),
    )
}

/// One background reading of the session's limits: the selection, its
/// config, and where to report a window learned.
pub(super) struct LimitsReading {
    pub(super) model: ModelRef,
    pub(super) cfg: config::Config,
    pub(super) op_tx: mpsc::WeakSender<AgentOp>,
    pub(super) generation: u64,
    pub(super) session_id: String,
}

impl LimitsReading {
    /// Detect the endpoint's engine (remembered once known, so a server that
    /// was not up at load is found here), read the window it enforces, and
    /// report one it names. An engine detected here is reported too, even
    /// when it names no window (`mlx_lm` reports none): what a frontend
    /// offers follows the engine (a `thinking` switch), so it is told the
    /// moment detection finishes.
    pub(super) async fn read_engine(self) {
        let _ = crate::detect_model_engine(Some(&self.model), &self.cfg).await;
        let learned = crate::read_model_engine_limits(Some(&self.model), &self.cfg)
            .await
            .is_some();
        // An engine detected for this endpoint (not named in config, not the
        // official cloud: those are known without a reading) changes what a
        // frontend offers. It is reported on every reading while it holds, a
        // gauge refresh a frontend that already knows the engine ignores.
        let detected = matches!(
            crate::bundle::model_facts::ModelFacts::engine_of(&self.model, &self.cfg),
            crate::bundle::model_facts::EngineFound::Detected(engine) if engine != model::Engine::Generic
        );
        if learned || detected {
            self.report().await;
        }
    }

    /// Tell the agent what was learned (a window, an engine): the gauge and
    /// the budget follow, and a frontend that watches the gauge refreshes.
    pub(super) async fn report(&self) {
        if let Some(op_tx) = self.op_tx.upgrade() {
            let _ = op_tx
                .send(AgentOp::ModelMetadataReady {
                    generation: self.generation,
                    session_id: self.session_id.clone(),
                })
                .await;
        }
    }
}
