//! The marker traits that `#[tool]` checks its types against. The derives in
//! `tool-macro` (`#[derive(ToolArgs)]`, `#[derive(ToolResult)]`) implement them
//! for a struct whose every field carries a `#[field(description = "...")]`,
//! so the model-facing schema of a tool's arguments and result is written as
//! attributes, never inferred from doc comments.
//!
//! Both traits are sealed: a type gets them only from the derive, which also
//! implements [`sealed::Sealed`]. The `sealed` module is public only because the
//! derive's expansion names it; it is hidden from the docs and not for use by hand.

use std::borrow::Cow;
use std::marker::PhantomData;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::ToolResponse;

/// The seal on [`ToolArgs`] and [`ToolResult`]. Implemented by the derives.
#[doc(hidden)]
pub mod sealed {
    pub trait Sealed {}
}

/// The arguments of a `#[tool]` method: decoded from the model's JSON and
/// described to it by the schema. Implemented by `#[derive(ToolArgs)]`.
pub trait ToolArgs: JsonSchema + DeserializeOwned + sealed::Sealed {}

/// A tool's result payload, the `T` of its [`ToolResponse`]. Implemented by
/// `#[derive(ToolResult)]`.
pub trait ToolResult: JsonSchema + Serialize + Clone + sealed::Sealed {}

/// A result envelope is a result when its payload is one.
impl<T: ToolResult> sealed::Sealed for ToolResponse<T> {}
impl<T: ToolResult> ToolResult for ToolResponse<T> {}

/// A result passed through untouched: the JSON some other crate produces, such
/// as a backend's answer, written to the model exactly as received. `T` names
/// the envelope's payload for the schema only; the value is never checked
/// against it, so a foreign answer of any shape goes through.
#[derive(Debug)]
pub struct RawEnvelope<T>(serde_json::Value, PhantomData<fn() -> T>);

impl<T> RawEnvelope<T> {
    /// Wrap an answer as it was received.
    #[must_use]
    pub fn new(value: serde_json::Value) -> Self {
        Self(value, PhantomData)
    }

    /// The answer as it was received.
    #[must_use]
    pub fn into_value(self) -> serde_json::Value {
        self.0
    }
}

// Manual, so that `T` need not be `Clone` for the wrapper to be.
impl<T> Clone for RawEnvelope<T> {
    fn clone(&self) -> Self {
        Self::new(self.0.clone())
    }
}

impl<T> Serialize for RawEnvelope<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T> Deserialize<'de> for RawEnvelope<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde_json::Value::deserialize(deserializer).map(Self::new)
    }
}

/// The schema of the envelope the answer is, `ToolResponse<T>`'s own.
impl<T: JsonSchema + Serialize + Clone> JsonSchema for RawEnvelope<T> {
    fn schema_name() -> Cow<'static, str> {
        ToolResponse::<T>::schema_name()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        ToolResponse::<T>::json_schema(generator)
    }
}

impl<T: JsonSchema + Serialize + Clone> sealed::Sealed for RawEnvelope<T> {}
impl<T: JsonSchema + Serialize + Clone> ToolResult for RawEnvelope<T> {}
