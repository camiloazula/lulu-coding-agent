//! What the run loop needs of its output type: a structured run's finish tool,
//! and the decode of an answer.

use model::ToolDef;

use super::TypedOutput;

/// What the run loop needs of its output type `O`, worked out once per run.
pub(super) struct OutputSpec<O> {
    /// `Some` for a structured run (`O` is not `String`): the finish tool it
    /// advertises, and the schema its arguments are coerced to.
    pub(super) finish: Option<FinishTool>,
    decode: fn(serde_json::Value) -> Result<O, serde_json::Error>,
}

/// The synthetic tool a structured run finishes with (`_return_output`).
pub(super) struct FinishTool {
    /// The tool as the model is offered it.
    pub(super) def: ToolDef,
    /// The output's JSON schema, which a weak model's loose finish-call
    /// arguments are coerced to before the strict decode; `None` when the
    /// schema does not serialize (the tool then offers a bare object).
    pub(super) schema: Option<serde_json::Value>,
}

impl<O: TypedOutput> OutputSpec<O> {
    /// The spec of `O`: a structured run's finish tool, named
    /// `finish_tool_name`, carries `O`'s schema.
    pub(super) fn of(finish_tool_name: &'static str) -> Self {
        let structured = std::any::TypeId::of::<O>() != std::any::TypeId::of::<String>();
        Self {
            finish: structured.then(|| FinishTool::of::<O>(finish_tool_name)),
            decode: serde_json::from_value::<O>,
        }
    }
}

impl<O> OutputSpec<O> {
    /// The output `value` is, if it is one.
    pub(super) fn decode(&self, value: serde_json::Value) -> Result<O, serde_json::Error> {
        (self.decode)(value)
    }
}

impl FinishTool {
    fn of<O: TypedOutput>(name: &'static str) -> Self {
        let schema = serde_json::to_value(schemars::schema_for!(O)).ok();
        let params = schema
            .clone()
            .unwrap_or(serde_json::json!({"type":"object"}));
        Self {
            def: ToolDef::new(
                name,
                "Return your final structured output. Call this tool to finish the task.",
                params,
            ),
            schema,
        }
    }
}
