//! JSON-RPC 2.0 envelope (architecture §5.1). No batches; string request ids.

use crate::error::ApiError;
use crate::ids::TraceId;
use crate::trace::{Timing, TraceMark};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Business-error JSON-RPC code (§11.1).
pub const BUSINESS_ERROR: i64 = -32000;
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;

/// The literal `"2.0"`; any other value fails to decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JsonRpcVersion;

impl Serialize for JsonRpcVersion {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str("2.0")
    }
}

impl<'de> Deserialize<'de> for JsonRpcVersion {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s == "2.0" {
            Ok(JsonRpcVersion)
        } else {
            Err(D::Error::custom(format!(
                "unsupported jsonrpc version {s:?}"
            )))
        }
    }
}

/// Request correlation id. Always a string in Yahui; it is not an idempotency key.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(pub String);

impl From<&str> for RequestId {
    fn from(s: &str) -> Self {
        RequestId(s.to_owned())
    }
}

crate::macros::open_enum! {
    /// Permission of the client device on whose behalf a hub forwards a request.
    pub enum Permission {
        Read => "read",
        Control => "control",
    }
}

/// Hub→source caller envelope: who a forwarded request is for (§5.5 "Hub 在转发时
/// 附上发起设备的权限"). Defense in depth only; the source still trusts its socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    /// Opaque, stable per client connection on the hub.
    pub client_id: String,
    pub permission: Permission,
    /// The device the connection belongs to, stable across its connections
    /// and across hubs (a hash of its key; the hub's owner socket:
    /// `owner:<hub id>`). Attachments are bound to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Set by a hub when the client is on the source's own machine: the
    /// hub's owner socket and a local (not ssh) link to this source.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

impl Caller {
    /// Whether this caller may perform writes (`command.submit`). Unknown
    /// permission words are treated as read-only.
    pub fn may_write(&self) -> bool {
        self.permission == Permission::Control
    }
}

/// A request. `P` defaults to raw JSON so a router can inspect `method` first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request<P = Value> {
    pub jsonrpc: JsonRpcVersion,
    pub id: RequestId,
    pub method: String,
    pub params: P,
    /// Set by a hub when it forwards a client's request to a source; absent
    /// for a local, fully trusted caller. Clients never send it to a hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
    /// The latency trace this request belongs to (`crate::trace`): set by a
    /// device with latency tracing on, kept by the hub when it forwards.
    /// Its response then carries `timing`, and pushes that follow it carry
    /// marks. Absent on every request of an untraced action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<TraceId>,
}

impl<P> Request<P> {
    pub fn new(id: impl Into<RequestId>, method: impl Into<String>, params: P) -> Self {
        Request {
            jsonrpc: JsonRpcVersion,
            id: id.into(),
            method: method.into(),
            params,
            caller: None,
            trace: None,
        }
    }

    /// The same request on behalf of `caller` (what a hub forwards).
    pub fn with_caller(mut self, caller: Caller) -> Self {
        self.caller = Some(caller);
        self
    }

    /// The same request as part of trace `id`.
    pub fn with_trace(mut self, id: TraceId) -> Self {
        self.trace = Some(id);
        self
    }
}

impl Request<Value> {
    /// Decodes `params` into a typed value.
    pub fn parse_params<P: DeserializeOwned>(&self) -> Result<P, serde_json::Error> {
        P::deserialize(&self.params)
    }
}

/// A notification (no id).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification<P = Value> {
    pub jsonrpc: JsonRpcVersion,
    pub method: String,
    pub params: P,
    /// Latency traces this push follows (`crate::trace`): only on a push to
    /// the client connection whose traced requests named what it concerns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traces: Vec<TraceMark>,
}

impl<P> Notification<P> {
    pub fn new(method: impl Into<String>, params: P) -> Self {
        Notification {
            jsonrpc: JsonRpcVersion,
            method: method.into(),
            params,
            traces: Vec::new(),
        }
    }
}

/// JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("json-rpc error {code}: {message}")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    /// Wraps a business error: `code = -32000`, `data = ApiError`.
    pub fn business(err: &ApiError) -> Self {
        RpcError {
            code: BUSINESS_ERROR,
            message: err.message.clone(),
            data: Some(serde_json::to_value(err).expect("ApiError serializes")),
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        RpcError {
            code: METHOD_NOT_FOUND,
            message: format!("method not found: {method}"),
            data: None,
        }
    }

    /// The structured business error, when this is a `-32000` error whose data decodes.
    pub fn api_error(&self) -> Option<ApiError> {
        if self.code != BUSINESS_ERROR {
            return None;
        }
        self.data
            .as_ref()
            .and_then(|d| ApiError::deserialize(d).ok())
    }
}

impl From<ApiError> for RpcError {
    fn from(e: ApiError) -> Self {
        RpcError::business(&e)
    }
}

/// A response: exactly one of `result` or `error`.
#[derive(Debug, Clone, PartialEq)]
pub struct Response<R = Value> {
    /// `None` only for errors that could not be attributed to a request (JSON `null`).
    pub id: Option<RequestId>,
    pub outcome: Result<R, RpcError>,
    /// What the servers did with a request that carried `trace`
    /// (`crate::trace`); absent otherwise.
    pub timing: Option<Timing>,
}

impl<R> Response<R> {
    pub fn ok(id: impl Into<RequestId>, result: R) -> Self {
        Response {
            id: Some(id.into()),
            outcome: Ok(result),
            timing: None,
        }
    }
    pub fn err(id: Option<RequestId>, error: RpcError) -> Self {
        Response {
            id,
            outcome: Err(error),
            timing: None,
        }
    }

    /// The same response with the servers' timing of a traced request.
    pub fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = Some(timing);
        self
    }
}

impl Response<Value> {
    /// Decodes the raw `result` into a typed value; errors pass through.
    pub fn parse_result<R: DeserializeOwned>(self) -> Result<Response<R>, serde_json::Error> {
        let outcome = match self.outcome {
            Ok(v) => Ok(R::deserialize(v)?),
            Err(e) => Err(e),
        };
        Ok(Response {
            id: self.id,
            outcome,
            timing: self.timing,
        })
    }
}

#[derive(Serialize)]
struct ResponseOut<'a, R> {
    jsonrpc: JsonRpcVersion,
    id: &'a Option<RequestId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a R>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a RpcError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timing: Option<&'a Timing>,
}

impl<R: Serialize> Serialize for Response<R> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let (result, error) = match &self.outcome {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(e)),
        };
        ResponseOut {
            jsonrpc: JsonRpcVersion,
            id: &self.id,
            result,
            error,
            timing: self.timing.as_ref(),
        }
        .serialize(s)
    }
}

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Deserialize)]
struct ResponseIn {
    #[allow(dead_code)]
    jsonrpc: JsonRpcVersion,
    id: Option<RequestId>,
    #[serde(default, deserialize_with = "present")]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
    #[serde(default)]
    timing: Option<Timing>,
}

impl<'de, R: DeserializeOwned> Deserialize<'de> for Response<R> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = ResponseIn::deserialize(d)?;
        let outcome = match (raw.result, raw.error) {
            (Some(r), None) => Ok(R::deserialize(r).map_err(D::Error::custom)?),
            (None, Some(e)) => Err(e),
            (Some(_), Some(_)) => {
                return Err(D::Error::custom("response has both result and error"))
            }
            (None, None) => return Err(D::Error::custom("response has neither result nor error")),
        };
        Ok(Response {
            id: raw.id,
            outcome,
            timing: raw.timing,
        })
    }
}

/// Any inbound message, classified by shape.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request(Request),
    Response(Response),
    Notification(Notification),
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let obj = v
            .as_object()
            .ok_or_else(|| D::Error::custom("message is not an object"))?;
        let has_method = obj.contains_key("method");
        let has_id = obj.contains_key("id");
        if has_method && has_id {
            Request::deserialize(v)
                .map(Message::Request)
                .map_err(D::Error::custom)
        } else if has_method {
            Notification::deserialize(v)
                .map(Message::Notification)
                .map_err(D::Error::custom)
        } else {
            Response::deserialize(v)
                .map(Message::Response)
                .map_err(D::Error::custom)
        }
    }
}

impl Serialize for Message {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Message::Request(r) => r.serialize(s),
            Message::Response(r) => r.serialize(s),
            Message::Notification(n) => n.serialize(s),
        }
    }
}
