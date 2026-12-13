//! The JSON-RPC 2.0 envelope a hook travels in: the request lulu writes,
//! the response it reads, `plugin/describe`, and the two version markers
//! ([`Protocol`] and [`JsonRpc`]) every line carries.

use std::borrow::Cow;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::hook_points::{to_value, HookMethod, HookPoint};

/// The version of the contract this build speaks.
pub const PROTOCOL: u32 = 1;

/// The contract version, always `1`: it serializes as `1` and refuses to
/// parse as anything else, so a reply of another protocol is a parse error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Protocol;

impl Serialize for Protocol {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(PROTOCOL)
    }
}

impl<'de> Deserialize<'de> for Protocol {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let version = u32::deserialize(deserializer)?;
        if version == PROTOCOL {
            Ok(Self)
        } else {
            Err(D::Error::custom(format!(
                "unsupported protocol {version}: this build speaks {PROTOCOL}"
            )))
        }
    }
}

impl JsonSchema for Protocol {
    fn schema_name() -> Cow<'static, str> {
        "Protocol".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "integer",
            "const": 1,
            "description": "The contract's version. Always 1."
        })
    }
}

/// The JSON-RPC version, always `"2.0"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JsonRpc;

impl Serialize for JsonRpc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("2.0")
    }
}

impl<'de> Deserialize<'de> for JsonRpc {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let version = String::deserialize(deserializer)?;
        if version == "2.0" {
            Ok(Self)
        } else {
            Err(D::Error::custom(format!(
                "unsupported jsonrpc version {version:?}: expected \"2.0\""
            )))
        }
    }
}

impl JsonSchema for JsonRpc {
    fn schema_name() -> Cow<'static, str> {
        "JsonRpc".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "const": "2.0" })
    }
}

/// The one request line lulu writes to a hook program's stdin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookRequest {
    pub jsonrpc: JsonRpc,
    /// Always `1`: one request per process.
    pub id: u64,
    pub method: HookMethod,
    /// The hook's input type, as JSON.
    pub params: Value,
}

impl HookRequest {
    /// The request that runs `method` with `params`, with the fixed `id` 1.
    pub fn new(method: HookMethod, params: Value) -> Self {
        Self {
            jsonrpc: JsonRpc,
            id: 1,
            method,
            params,
        }
    }

    /// The request for `point` with `params`.
    pub fn for_hook(point: HookPoint, params: Value) -> Self {
        Self::new(point.method(), params)
    }

    /// The `plugin/describe` request.
    pub fn describe() -> Self {
        Self::new(HookMethod::Describe, to_value(&DescribeIn::fixture()))
    }

    /// The request as the single line written on stdin, without the newline.
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The one response line a hook program writes to stdout: a `result` or an
/// `error`, never both and never neither (either fails to parse).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum HookResponse {
    Success(HookSuccess),
    Failure(HookFailure),
}

/// A response that carries a `result`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookSuccess {
    pub jsonrpc: JsonRpc,
    pub id: u64,
    /// The hook's reply type, as JSON.
    pub result: Value,
}

/// A response that carries an `error`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookFailure {
    pub jsonrpc: JsonRpc,
    pub id: u64,
    pub error: RpcError,
}

/// A JSON-RPC 2.0 error object. Any error fails the hook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl HookResponse {
    /// The `id` the response carries, to check it echoes the request's.
    pub fn id(&self) -> u64 {
        match self {
            Self::Success(success) => success.id,
            Self::Failure(failure) => failure.id,
        }
    }

    /// A success carrying `result`, with `id` 1.
    pub fn success(result: Value) -> Self {
        Self::Success(HookSuccess {
            jsonrpc: JsonRpc,
            id: 1,
            result,
        })
    }

    /// A failure with `code` and `message`, with `id` 1.
    pub fn failure(code: i64, message: impl Into<String>) -> Self {
        Self::Failure(HookFailure {
            jsonrpc: JsonRpc,
            id: 1,
            error: RpcError {
                code,
                message: message.into(),
                data: None,
            },
        })
    }
}

/// The `params` of `plugin/describe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DescribeIn {
    pub protocol: Protocol,
}

impl DescribeIn {
    pub fn fixture() -> Self {
        Self { protocol: Protocol }
    }
}

/// The `result` of `plugin/describe`: the protocol a command speaks and the
/// hook points it implements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DescribeReply {
    pub protocol: Protocol,
    pub hooks: Vec<HookPoint>,
}
