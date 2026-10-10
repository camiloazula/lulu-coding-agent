//! The marker traits that `#[tool]` checks its types against. The derives in
//! `tool-macro` (`#[derive(ToolArgs)]`, `#[derive(ToolResult)]`) implement them
//! for a struct whose every field carries a `#[field(description = "...")]`,
//! so the model-facing schema of a tool's arguments and result is written as
//! attributes, never inferred from doc comments.

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::ToolResponse;

/// The arguments of a `#[tool]` method: decoded from the model's JSON and
/// described to it by the schema. Implemented by `#[derive(ToolArgs)]`.
pub trait ToolArgs: JsonSchema + DeserializeOwned {}

/// A tool's result payload, the `T` of its [`ToolResponse`]. Implemented by
/// `#[derive(ToolResult)]`.
pub trait ToolResult: JsonSchema + Serialize + Clone {}

/// A result envelope is a result when its payload is one.
impl<T: ToolResult> ToolResult for ToolResponse<T> {}
