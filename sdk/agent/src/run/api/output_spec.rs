//! What the run loop needs of its output type: a structured run's finish tool,
//! and the check of an answer.

use model::ToolDef;

use crate::run::{RunError, TypedOutput};

/// What the run loop needs of its output type `O`, worked out once per run.
/// The loop holds the output as JSON; the caller's sink decodes it.
pub(in crate::run) struct OutputSpec {
    /// `Some` for a structured run (`O` is not `String`): the finish tool it
    /// advertises, and the schema its arguments are coerced to.
    pub(in crate::run) finish: Option<FinishTool>,
    check: fn(&serde_json::Value) -> Result<(), serde_json::Error>,
}

/// The synthetic tool a structured run finishes with (`_return_output`).
pub(in crate::run) struct FinishTool {
    /// The tool as the model is offered it.
    pub(in crate::run) def: ToolDef,
    /// The output's JSON schema, which a weak model's loose finish-call
    /// arguments are coerced to before the strict decode; `None` when the
    /// schema does not serialize (the tool then offers a bare object).
    pub(in crate::run) schema: Option<serde_json::Value>,
}

impl OutputSpec {
    /// The spec of `O`: a structured run's finish tool, named
    /// `finish_tool_name`, carries `O`'s schema.
    pub(super) fn of<O: TypedOutput>(finish_tool_name: &'static str) -> Self {
        let structured = std::any::TypeId::of::<O>() != std::any::TypeId::of::<String>();
        Self {
            finish: structured.then(|| FinishTool::of::<O>(finish_tool_name)),
            check: decodes_as::<O>,
        }
    }

    /// Whether `value` is an output, and the decode's error when it is not.
    pub(in crate::run) fn check(&self, value: &serde_json::Value) -> Result<(), serde_json::Error> {
        (self.check)(value)
    }
}

/// Whether `value` decodes as an `O`: the same decode the caller's sink runs,
/// so a failure carries the same text.
fn decodes_as<O: TypedOutput>(value: &serde_json::Value) -> Result<(), serde_json::Error> {
    serde_json::from_value::<O>(value.clone()).map(drop)
}

/// The error of an output that did not decode as the run's output type, with
/// the decode's text: the one error every decode of the output fails with,
/// the run's check and the caller's alike.
pub(in crate::run) fn output_parse(error: &serde_json::Error) -> RunError {
    RunError::OutputParse {
        error: error.to_string(),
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
