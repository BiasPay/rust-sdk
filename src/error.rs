//! Error types for the Bias SDK.
//!
//! API errors are returned by the server as `{"object": "error", "error": {...}}`
//! bodies, usually with a 4xx/5xx status. The transport layer converts those into
//! [`Error::Api`] so callers can use ordinary `?`/`match` on a [`Result`].

use std::collections::HashMap;

/// Convenience alias for results returned by SDK methods.
pub type Result<T> = std::result::Result<T, Error>;

/// Any error that can occur while making a request.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A structured error returned by the API.
    #[error("{0}")]
    Api(#[from] Box<ApiError>),

    /// A transport-level failure (connection, TLS, timeout). Preserves
    /// [`reqwest::Error`] so callers can inspect `.is_timeout()` etc.
    #[error("transport error: {0}")]
    Transport(#[from] reqwest::Error),

    /// The response body could not be deserialized into the expected type.
    #[error("failed to deserialize response: {0}")]
    Deserialize(#[from] serde_json::Error),

    /// A non-2xx response that did not carry a recognizable error body.
    #[error("unexpected HTTP {status}")]
    #[non_exhaustive]
    Unexpected {
        status: u16,
        request_id: Option<String>,
        body: String,
    },
}

/// A structured error returned by the Bias API.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ApiError {
    /// The category of error, with any type-specific data attached.
    pub kind: ApiErrorKind,
    /// A machine-readable code (e.g. `resource_missing`), when present.
    pub code: Option<String>,
    /// A message describing the error, written for developers.
    pub message: String,
    /// A message written for the customer, safe to show them as is, when the API wrote one.
    pub customer_message: Option<String>,
    /// The request parameter that caused the error, when applicable.
    pub param: Option<String>,
    /// Whether the error occurred in live mode.
    pub live: Option<bool>,
    /// The HTTP status code of the response.
    pub status: u16,
    /// The server-assigned request id, useful for support and tracing.
    pub request_id: Option<String>,
}

/// The category of an [`ApiError`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum ApiErrorKind {
    /// The request was malformed or referenced a missing/invalid resource.
    InvalidRequest,
    /// The API key was missing, invalid, or revoked.
    Authentication,
    /// A payment could not be processed.
    #[non_exhaustive]
    Payment {
        decline_code: Option<String>,
        network_decline_code: Option<String>,
    },
    /// An idempotency key was reused with a different request.
    Idempotency,
    /// Too many requests were sent in a given window.
    RateLimit,
    /// The API encountered an internal error.
    Server,
    /// An error type not known to this version of the SDK.
    Other(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (status {}", self.message, self.status)?;
        if let Some(code) = &self.code {
            write!(f, ", code {code}")?;
        }
        if let Some(rid) = &self.request_id {
            write!(f, ", request {rid}")?;
        }
        write!(f, ")")
    }
}

impl std::error::Error for ApiError {}

/// Build the most specific [`ApiError`] from a non-2xx (or error-body) response.
pub(crate) fn api_error_from_response(
    status: u16,
    request_id: Option<String>,
    body: &serde_json::Value,
) -> ApiError {
    let error = body.get("error").and_then(|e| e.as_object());
    let get_str = |key: &str| -> Option<String> {
        error
            .and_then(|e| e.get(key))
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    };

    let type_ = get_str("type");
    let code = get_str("code");
    let message = get_str("message").unwrap_or_else(|| format!("HTTP {status}"));
    let customer_message = get_str("customer_message");
    let param = get_str("param");
    let live = error.and_then(|e| e.get("live")).and_then(|v| v.as_bool());

    let kind = classify(status, type_.as_deref(), code.as_deref(), error);

    ApiError {
        kind,
        code,
        message,
        customer_message,
        param,
        live,
        status,
        request_id,
    }
}

fn classify(
    status: u16,
    type_: Option<&str>,
    code: Option<&str>,
    error: Option<&serde_json::Map<String, serde_json::Value>>,
) -> ApiErrorKind {
    // An invalid API key arrives as invalid_request_error/401; surface it as the
    // more specific Authentication kind.
    if status == 401 || status == 403 || code == Some("invalid_api_key") {
        return ApiErrorKind::Authentication;
    }
    match type_ {
        Some("invalid_request_error") => ApiErrorKind::InvalidRequest,
        Some("payment_error") => ApiErrorKind::Payment {
            decline_code: error
                .and_then(|e| e.get("decline_code"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            network_decline_code: error
                .and_then(|e| e.get("network_decline_code"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
        },
        Some("idempotency_error") => ApiErrorKind::Idempotency,
        Some("rate_limit_error") => ApiErrorKind::RateLimit,
        Some("server_error") => ApiErrorKind::Server,
        Some(other) => ApiErrorKind::Other(other.to_owned()),
        None => classify_by_status(status),
    }
}

fn classify_by_status(status: u16) -> ApiErrorKind {
    match status {
        429 => ApiErrorKind::RateLimit,
        409 => ApiErrorKind::Idempotency,
        s if (400..500).contains(&s) => ApiErrorKind::InvalidRequest,
        _ => ApiErrorKind::Server,
    }
}

/// Whether a request id header is present, regardless of casing variant.
pub(crate) fn request_id_from(headers: &reqwest::header::HeaderMap) -> Option<String> {
    for key in ["request-id", "x-request-id"] {
        if let Some(s) = headers.get(key).and_then(|v| v.to_str().ok()) {
            return Some(s.to_owned());
        }
    }
    None
}

/// Arbitrary metadata attached to resources.
pub type Metadata = HashMap<String, MetadataValue>;

/// A value in a [`Metadata`] map: string, number, boolean, or null.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum MetadataValue {
    String(String),
    Number(f64),
    Bool(bool),
    Null,
}
