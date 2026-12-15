//! The bounds a [`Runner`](crate::run::Runner)'s dependency and output types meet, named once.

use schemars::JsonSchema;
use serde::de::DeserializeOwned;

/// What a [`Runner`](crate::run::Runner) needs of its dependency type `D`: a value
/// it can clone into each tool call and share across tasks.
pub trait Deps: Clone + Send + Sync + 'static {}

impl<T: Clone + Send + Sync + 'static> Deps for T {}

/// What a [`Runner`](crate::run::Runner) needs of its output type `O`: a value with
/// a schema for the `_return_output` tool, decoded from the model's reply.
pub trait TypedOutput: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static {}

impl<T: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static> TypedOutput for T {}
