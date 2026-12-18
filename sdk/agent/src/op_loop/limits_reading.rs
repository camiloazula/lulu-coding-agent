//! Reading the session's limits in the background: when the limits are read
//! again, how long a first turn waits for the reading, what a learned limit
//! belongs to, and the reading itself.

use model::ModelRef;
use tokio::sync::mpsc;

use super::ops::AgentOp;
use super::recorder::EventSink;
use super::Agent;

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

impl Agent {
    /// `session_id` is the conversation whose gauge a successful probe
    /// republishes.
    pub(super) async fn schedule_model_metadata_preload(&mut self, session_id: &str) {
        if let Some(task) = self.readings.task.take() {
            task.abort();
            let _ = task.await;
        }
        self.readings.generation = self.readings.generation.wrapping_add(1).max(1);
        self.readings.first_pending = false;
        let Some(reading) = self.limits_reading(session_id) else {
            return;
        };
        self.readings.first_pending = true;
        self.readings.task = Some(tokio::spawn(async move {
            if crate::preload_model_metadata(Some(&reading.model), &reading.cfg)
                .await
                .is_some()
            {
                reading.report().await;
            }
            // The window first (it sizes the next turn); then the engine,
            // in the same tracked task, so a model switch cancels both.
            reading.read_engine().await;
        }));
    }

    /// After a turn in `session_id`, read the engine's limits again when they
    /// are still unsettled ([`AgentBundle::limits_worth_reading_again`](crate::AgentBundle::limits_worth_reading_again)), in
    /// the background as at load: an engine that loads a model on its first
    /// request knows its window only then. Skipped while a reading still
    /// runs, the load's or the turn before's: that turn spends none of the
    /// reads below. A window learned this way refreshes the gauge.
    /// Only a turn the server `answered` counts toward the reads an unknown
    /// window gets: one that failed before it (a server not up yet) proves
    /// nothing about the window.
    pub(super) fn reread_limits_after_turn(&mut self, session_id: &str, answered: bool) {
        if self
            .readings
            .task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        let counted = match self.bundle.limits_worth_reading_again(session_id) {
            None => return,
            // A window that stays unknown would cost a request every turn.
            Some(crate::RereadWhy::Unsettled) => {
                if self.readings.unsettled >= UNSETTLED_REREADS {
                    return;
                }
                answered
            }
            Some(crate::RereadWhy::BeyondWindow) => false,
        };
        let Some(reading) = self.limits_reading(session_id) else {
            return;
        };
        if counted {
            self.readings.unsettled += 1;
        }
        self.readings.task = Some(tokio::spawn(reading.read_engine()));
    }

    /// What a background reading of the limits needs, under the current
    /// generation (a model switch bumps it and aborts the task). `None`
    /// without a model selection or once the agent's op queue is gone.
    fn limits_reading(&self, session_id: &str) -> Option<LimitsReading> {
        // The bundle's own selection wins; fall back to config when the agent
        // started without one.
        let model = self
            .bundle
            .model
            .clone()
            .or_else(|| self.bundle.config.model.clone())?;
        Some(LimitsReading {
            model,
            cfg: (*self.bundle.config).clone(),
            op_tx: self.internal_op_tx.clone()?,
            generation: self.readings.generation,
            session_id: session_id.to_string(),
        })
    }

    pub(super) async fn stop_model_metadata_preload(&mut self) {
        self.readings.generation = self.readings.generation.wrapping_add(1).max(1);
        if let Some(task) = self.readings.task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    /// `AgentOp::ModelMetadataReady`: the gauge again, if the reading is still
    /// the current one.
    pub(super) async fn model_metadata_ready(
        &mut self,
        generation: u64,
        session_id: &str,
        event_tx: &EventSink,
    ) {
        if generation == self.readings.generation {
            self.emit_context_usage(session_id, event_tx).await;
        }
    }

    /// The first turn after a load waits, up to `readings.first_wait`, for the
    /// load's reading of the engine (`schedule_model_metadata_preload`): an
    /// engine left to detection is found, and its window and effort levels
    /// read, by that background task, and a request built before it ends
    /// carries no thinking fields, no cap and no off switch. Later turns, a
    /// reading that ended, and an official cloud (known without a reading)
    /// never wait ([`waits_for`]); a reading still running when the bound
    /// passes goes on in the background, and the turn goes out as it is.
    pub(super) async fn await_first_reading(&mut self) {
        if !std::mem::take(&mut self.readings.first_pending) {
            return;
        }
        let wait = self.readings.first_wait;
        let Some(task) = self.readings.task.as_mut() else {
            return;
        };
        if task.is_finished() {
            return;
        }
        let Some(model) = self
            .bundle
            .model
            .as_ref()
            .or(self.bundle.config.model.as_ref())
        else {
            return;
        };
        if !waits_for(crate::bundle::model_facts::ModelFacts::engine_of(
            model,
            &self.bundle.config,
        )) {
            return;
        }
        // Borrowed, not taken: a handle dropped here would detach the task,
        // and dropping the agent aborts it through `stop_model_metadata_preload`.
        if tokio::time::timeout(wait, task).await.is_ok() {
            // Finished: a handle must not be polled again (a later stop
            // awaits it). What it learned reaches the agent as
            // `ModelMetadataReady`, queued by the task itself.
            self.readings.task = None;
        }
    }
}

/// Whether a turn waits for the load's reading of an engine known this way:
/// not for an official cloud, whose engine is known without one and whose
/// reading is a model list a turn does not need; yes for one found by
/// detection (or not yet found) and for one named in config, which still has
/// its window and effort levels read in that task.
fn waits_for(found: crate::bundle::model_facts::EngineFound) -> bool {
    use crate::bundle::model_facts::EngineFound;
    match found {
        EngineFound::NotDetected | EngineFound::Detected(_) | EngineFound::Configured(_) => true,
        EngineFound::OfficialCloud(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::waits_for;
    use crate::bundle::model_facts::EngineFound;
    use model::Engine;

    /// A turn waits for the load's reading wherever the engine is found by
    /// reading or named in config, and never for an official cloud.
    #[test]
    fn only_an_official_cloud_goes_without_waiting() {
        assert!(waits_for(EngineFound::NotDetected));
        assert!(waits_for(EngineFound::Detected(Engine::Vllm)));
        assert!(waits_for(EngineFound::Detected(Engine::Generic)));
        assert!(waits_for(EngineFound::Configured(Engine::Ollama)));
        assert!(!waits_for(EngineFound::OfficialCloud(Engine::Anthropic)));
        assert!(!waits_for(EngineFound::OfficialCloud(Engine::OpenAi)));
    }
}
