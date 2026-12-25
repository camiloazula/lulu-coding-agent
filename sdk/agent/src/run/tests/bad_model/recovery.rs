//! The way back from an unfinished turn, with the session around the
//! run: turns go through the bundle's conversation layer over the real
//! memory capability, so what is loaded, resumed and saved is what a user of
//! `lulu` gets. The next message resumes an unfinished turn whatever its
//! words; a second stall gives up; errored and cancelled turns resume the
//! same way; `/retry` starts the question over.
use super::jobs::JobSeenOver;
use super::*;
use crate::{AgentBundle, TurnEnd, TurnError, TurnRequest};
use capability_permission::PermissionConfigExt as _;

mod jobs;
mod kept;
mod resume;
mod retry;

const QUESTION: &str = "what is in notes.md?";

/// What opens the note on a resumed turn, and what names it.
const RESUME_OPEN: &str = "<lulu_notice kind=\"unfinished_turn\">";
const RESUME_KIND: &str = "kind=\"unfinished_turn\"";

/// A session over a fresh workspace holding `notes.md`: the bad-model runner
/// plus the memory capability, whose transcripts stay in the workspace.
struct Session {
    dir: tempfile::TempDir,
    bundle: AgentBundle,
    id: String,
    requests: Arc<Mutex<Vec<CompletionRequest>>>,
}

impl Session {
    fn new(model: ScriptedModel, id: &str) -> Self {
        Self::in_mode(model, id, None)
    }

    /// [`Self::new`] with the permission mode the config names (`bypass`
    /// lets the scripted model run a command that changes the machine).
    fn in_mode(model: ScriptedModel, id: &str, mode: Option<&str>) -> Self {
        Self::capped(model, id, mode, 60)
    }

    /// [`Self::in_mode`] with the turn's iteration limit set to `capability`.
    fn capped(model: ScriptedModel, id: &str, mode: Option<&str>, capability: u32) -> Self {
        Self::built(model, id, mode, capability, None)
    }

    /// [`Self::in_mode`] with the shell's foreground budget, and so a
    /// `wait`, `secs` long.
    fn with_foreground(model: ScriptedModel, id: &str, mode: &str, secs: u64) -> Self {
        Self::built(model, id, Some(mode), 60, Some(secs))
    }

    fn built(
        model: ScriptedModel,
        id: &str,
        mode: Option<&str>,
        capability: u32,
        foreground_secs: Option<u64>,
    ) -> Self {
        let dir = tempfile::tempdir().expect("temp workspace");
        std::fs::write(dir.path().join("notes.md"), "alpha-marker\n").expect("fixture");
        let requests = model.requests.clone();
        let mut io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        if let Some(secs) = foreground_secs {
            io = io.with_foreground_secs(secs);
        }
        let memory = capability_memory::MemoryCapability::with_file_backend(
            dir.path().join(".session-records"),
        );
        let mut builder = Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(capability);
        for tool in io.tools() {
            builder = builder.tool(tool);
        }
        let permission = PermissionCapability::default();
        if let Some(mode) = mode {
            let mut cfg = config::Config::default();
            cfg.set_permission_mode(mode);
            permission.configure(&cfg);
        }
        let runner = Arc::new(
            builder
                .capabilities(vec![
                    Arc::new(io) as Arc<dyn Capability>,
                    capability_sanitizer::register(),
                    Arc::new(memory),
                    capability_grounding::register(),
                    Arc::new(permission),
                    Arc::new(JobSeenOver),
                ])
                .build()
                .expect("test agent has a model"),
        );
        let bundle = AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(model::ModelRef::new(
                model::ProviderName::openai(),
                "scripted",
            )),
            None,
            vec![dir.path().to_path_buf()],
        )
        .expect("test bundle has unambiguous singleton resources");
        Self {
            dir,
            bundle,
            id: id.to_string(),
            requests,
        }
    }

    fn request(&self, text: &str, retry: bool) -> TurnRequest {
        TurnRequest {
            session_id: self.id.clone(),
            run_id: crate::bundle::tool_offload::new_run_id(),
            text: text.to_string(),
            images: Vec::new(),
            approval: Arc::new(capabilities_core::DeniedApproval),
            cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
            retry,
        }
    }

    /// Run one turn and save it, as the session layer does: a settled turn
    /// is recorded, a failed run is recorded with its marker.
    async fn turn(&self, text: &str, retry: bool) -> Option<Ended> {
        self.run(self.request(text, retry)).await
    }

    /// [`Self::turn`] for a message that carries images.
    async fn turn_with_images(&self, text: &str, images: Vec<Part>) -> Option<Ended> {
        let mut request = self.request(text, false);
        request.images = images;
        self.run(request).await
    }

    async fn run(&self, request: TurnRequest) -> Option<Ended> {
        let text = request.text.clone();
        let text = text.as_str();
        let run_id = request.run_id.clone();
        match self.bundle.run_turn(request, None).await {
            Ok(TurnEnd::Settled(settled)) => {
                let kept = Ended {
                    output: settled.output().to_string(),
                    incomplete: settled.incomplete().cloned(),
                };
                let record = self.bundle.record_turn(settled).await;
                self.save(record).await;
                Some(kept)
            }
            Ok(TurnEnd::Deferred(_)) => panic!("nothing here defers"),
            Err(TurnError::Agent(_)) => {
                let record = self
                    .bundle
                    .record_errored_turn(&self.id, &run_id, text, Vec::new())
                    .await
                    .expect("the conversation reads");
                self.save(record).await;
                None
            }
            Err(error) => panic!("the conversation loads: {error}"),
        }
    }

    /// Start a turn, give up on it once the model has its request number
    /// `requests` (1 the first), which hangs, and record it cancelled, as the
    /// session layer does when the user presses Esc.
    async fn turn_cancelled_at(&self, text: &str, requests: usize) {
        let request = self.request(text, false);
        let run_id = request.run_id.clone();
        let cleanup = request.cleanup_tracker.clone();
        let run = self.bundle.run_turn(request, None);
        tokio::select! {
            _ = run => panic!("the turn ended before it was cancelled"),
            () = self.requests_seen(requests) => {}
        }
        cleanup.wait().await;
        self.bundle.end_run_jobs(&self.id, &run_id).await;
        let record = self
            .bundle
            .record_cancelled_turn(&self.id, &run_id, text, Vec::new(), None)
            .await
            .expect("the conversation reads");
        self.save(record).await;
    }

    /// Wait until the model has received `count` requests.
    async fn requests_seen(&self, count: usize) {
        while self.requests().len() < count {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    async fn save(&self, record: crate::TurnRecord) {
        assert!(matches!(self.bundle.save_turn(record).await, Some(Ok(_))));
    }

    /// Every request the model has received so far.
    fn requests(&self) -> Vec<CompletionRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// The saved conversation's messages, as text.
    async fn transcript(&self) -> Vec<String> {
        let memory = self.bundle.session_memory().expect("memory is loaded");
        memory
            .load_transcript(&self.id)
            .await
            .expect("the conversation was saved")
            .iter()
            .map(Message::text_content)
            .collect()
    }

    fn journal(&self) -> Vec<history::HistoryEvent> {
        let memory = self.bundle.session_memory().expect("memory is loaded");
        let layout = memory.layout(&self.id).expect("valid test session id");
        history::read_events_nofollow(self.dir.path(), &layout).expect("journal reads")
    }
}

/// How a turn ended: its answer, or why it stopped.
struct Ended {
    output: String,
    incomplete: Option<TurnIncomplete>,
}

impl Ended {
    fn output(&self) -> &str {
        &self.output
    }

    fn incomplete(&self) -> Option<&TurnIncomplete> {
        self.incomplete.as_ref()
    }
}

/// What the user's message of `request` says, without the context the
/// capabilities add for that request alone.
fn last_message(request: &CompletionRequest) -> String {
    let text = request
        .messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    let header = format!("\n\n{}", capabilities_core::TAIL_CONTEXT_OPEN);
    text.split(&header).next().unwrap_or_default().to_string()
}

/// Whether any message of `request` contains `needle`.
fn mentions(request: &CompletionRequest, needle: &str) -> bool {
    request
        .messages
        .iter()
        .any(|message| message.text_content().contains(needle))
}

/// Two stalls: the nudge, then the turn ends incomplete.
fn stall_twice() -> Vec<Vec<StreamEvent>> {
    vec![
        text_turn("Let me read the remaining crates:"),
        text_turn("I'll read the key crates next."),
    ]
}
