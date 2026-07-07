use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::{marker::PhantomData, sync::Arc};

use capabilities_core::Capability;
use model::{Model, Tool};

use super::{Agent, AgentBuilder, DEFAULT_MAX_ITERATIONS};

impl<
        D: Clone + Send + Sync + 'static,
        O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
    > AgentBuilder<D, O>
{
    pub fn new() -> Self {
        Self {
            model: None,
            system_prompt: String::new(),
            tools: Vec::new(),
            capabilities: Vec::new(),
            max_iterations: DEFAULT_MAX_ITERATIONS,
            max_repair_attempts: 0,
            finish_tool_name: "_return_output",
            _phantom: PhantomData,
        }
    }

    pub fn model(mut self, m: impl Model) -> Self {
        self.model = Some(Arc::new(m));
        self
    }

    pub fn model_arc(mut self, m: Arc<dyn Model>) -> Self {
        self.model = Some(m);
        self
    }

    pub fn system_prompt(mut self, s: impl Into<String>) -> Self {
        self.system_prompt = s.into();
        self
    }

    pub fn tool(mut self, t: Tool<D>) -> Self {
        self.tools.push(t);
        self
    }

    /// Install the loaded capabilities so the run loop can fire their lifecycle
    /// hooks. Only meaningful for the production `Agent<CapabilityContext, _>`
    /// (hooks fire only when the run's deps downcast to `CapabilityContext`);
    /// test agents over other deps types leave this empty and stay hook-free.
    pub fn capabilities(mut self, caps: Vec<Arc<dyn Capability>>) -> Self {
        self.capabilities = caps;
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

    pub fn build(self) -> Agent<D, O> {
        Agent {
            #[allow(
                clippy::expect_used,
                reason = "builder invariant: model is required before build()"
            )]
            model: self.model.expect("model is required"),
            system_prompt: self.system_prompt,
            tools: self.tools,
            capabilities: Arc::from(self.capabilities.into_boxed_slice()),
            max_iterations: self.max_iterations,
            max_repair_attempts: self.max_repair_attempts,
            finish_tool_name: self.finish_tool_name,
            _phantom: PhantomData,
        }
    }
}

impl<D, O> Default for AgentBuilder<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new()
    }
}
