use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::{marker::PhantomData, sync::Arc};

use capabilities_core::{Capability, CapabilityContext, LiveSetting};
use model::{Model, Tool};

use super::{
    CapabilityAdapter, CapabilitySet, Runner, RunnerBuildError, RunnerBuilder,
    DEFAULT_MAX_ITERATIONS,
};

impl<
        D: Clone + Send + Sync + 'static,
        O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
    > RunnerBuilder<D, O>
{
    pub fn new() -> Self {
        Self {
            model: None,
            system_prompt: String::new(),
            tools: Vec::new(),
            capabilities: Vec::new(),
            capability_adapter: None,
            effort: None,
            thinking: None,
            max_iterations: DEFAULT_MAX_ITERATIONS,
            max_repair_attempts: 0,
            finish_tool_name: "_return_output",
            _phantom: PhantomData,
        }
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn model(mut self, m: impl Model) -> Self {
        self.model = Some(Arc::new(m));
        self
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn model_arc(mut self, m: Arc<dyn Model>) -> Self {
        self.model = Some(m);
        self
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn system_prompt(mut self, s: impl Into<String>) -> Self {
        self.system_prompt = s.into();
        self
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn tool(mut self, t: Tool<D>) -> Self {
        self.tools.push(t);
        self
    }

    /// Send each request the reasoning effort `setting` holds for its session
    /// (see [`crate::effort_setting`]). Without it, no effort is sent.
    pub fn effort(mut self, setting: LiveSetting) -> Self {
        self.effort = Some(setting);
        self
    }

    /// Let a session turn thinking `on` or `off` with `setting` (see
    /// [`crate::thinking_setting`]), apart from its effort.
    pub fn thinking(mut self, setting: LiveSetting) -> Self {
        self.thinking = Some(setting);
        self
    }

    /// Override the run-loop iteration ceiling (default
    /// [`DEFAULT_MAX_ITERATIONS`]).
    pub fn max_iterations(mut self, n: u32) -> Self {
        self.max_iterations = n;
        self
    }

    /// How many times a structured-output run (`O != String`) may re-prompt
    /// a weak model that produced an *invalid* final output before giving up.
    /// Default `0` keeps the legacy behavior: the first `_return_output` parse
    /// failure — or the first terminal turn with no `_return_output` call —
    /// aborts the run. Each repair feeds the exact schema error back as a user
    /// message and lets the model try again; the transcript stays valid
    /// (every tool call gets a matching result) so the retry is replayable.
    pub fn max_repair_attempts(mut self, n: u32) -> Self {
        self.max_repair_attempts = n;
        self
    }

    pub fn build(self) -> Result<Runner<D, O>, RunnerBuildError> {
        Ok(Runner {
            model: self.model.ok_or(RunnerBuildError::MissingModel)?,
            system_prompt: self.system_prompt,
            tools: self.tools,
            capabilities: CapabilitySet::from(self.capabilities),
            capability_adapter: self.capability_adapter,
            effort: self.effort,
            thinking: self.thinking,
            max_iterations: self.max_iterations,
            max_repair_attempts: self.max_repair_attempts,
            finish_tool_name: self.finish_tool_name,
            _phantom: PhantomData,
        })
    }
}

impl<O> RunnerBuilder<CapabilityContext, O>
where
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Install capabilities and their typed production-context bridge.
    ///
    /// This method deliberately exists only for `CapabilityContext` builders:
    /// lifecycle hooks and capability-owned context mutation cannot be enabled
    /// for an unrelated generic dependency type.
    pub fn capabilities(mut self, caps: Vec<Arc<dyn Capability>>) -> Self {
        self.capabilities = caps;
        self.capability_adapter = Some(CapabilityAdapter::production());
        self
    }
}

impl<D, O> Default for RunnerBuilder<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new()
    }
}
