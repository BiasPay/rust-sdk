//! Request execution: URL building, serialization, retries, and error dispatch.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::time::Duration;

use crate::client::Client;
use crate::error::{Error, api_error_from_response, request_id_from};

/// A fully described request, assembled by generated resource methods.
pub struct RequestSpec<'a, P: Serialize> {
    pub method: &'static str,
    pub path: &'static str,
    /// `(name, value)` pairs substituted into `{name}` placeholders in `path`.
    pub path_params: &'a [(&'static str, String)],
    /// The operation's query+body params, serialized and split via `query_keys`.
    pub params: Option<&'a P>,
    /// Param field names that belong in the query string; the rest form the body.
    pub query_keys: &'a [&'static str],
    pub content_type: &'static str,
}

/// Outcome of a single HTTP attempt.
struct RawResponse {
    status: u16,
    request_id: Option<String>,
    bytes: bytes::Bytes,
}

fn substitute_path(path: &str, params: &[(&str, String)]) -> String {
    let mut out = path.to_owned();
    for (name, value) in params {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// Serialize params into a JSON object and split it into (query, body) halves.
fn split_params<P: Serialize>(
    params: Option<&P>,
    query_keys: &[&str],
) -> Result<(Vec<(String, String)>, serde_json::Value), Error> {
    let mut query_map = serde_json::Map::new();
    let mut body = serde_json::Map::new();
    if let Some(p) = params
        && let serde_json::Value::Object(map) = serde_json::to_value(p)?
    {
        for (k, v) in map {
            if query_keys.contains(&k.as_str()) {
                query_map.insert(k, v);
            } else {
                body.insert(k, v);
            }
        }
    }
    let body_value = if body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::Value::Object(body)
    };
    Ok((render_query(&query_map), body_value))
}

/// Render a JSON query object into `(key, value)` pairs. Non-scalar values are
/// JSON-encoded (matching the server's expectation for nested filter objects).
fn render_query(query: &serde_json::Map<String, serde_json::Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (k, v) in query {
        let rendered = match v {
            serde_json::Value::Null => continue,
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            other => other.to_string(),
        };
        out.push((k.clone(), rendered));
    }
    out
}

fn should_retry_status(status: u16) -> bool {
    status == 429 || status >= 500
}

fn backoff_delay(attempt: usize) -> Duration {
    // Exponential with a 15s ceiling: 0.2s, 0.4s, 0.8s, ...
    let millis = (200u64.saturating_mul(1 << attempt.min(7))).min(15_000);
    Duration::from_millis(millis)
}

impl Client {
    /// Run one HTTP attempt against a prepared URL/query/body.
    async fn send_once(
        &self,
        method: &str,
        url: &str,
        query: &[(String, String)],
        body: &serde_json::Value,
        content_type: &str,
        idempotency_key: Option<&str>,
    ) -> Result<RawResponse, Error> {
        let mut req = self
            .inner
            .http
            .request(method.parse().expect("valid HTTP method"), url)
            .bearer_auth(&self.inner.api_key)
            .header("api-version", &self.inner.api_version)
            .query(query);

        if let Some(key) = idempotency_key {
            req = req.header("idempotency-key", key);
        }
        if !body.is_null() {
            req = if content_type == "multipart/form-data" {
                req.multipart(build_multipart(body))
            } else {
                req.json(body)
            };
        }

        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let request_id = request_id_from(resp.headers());
        let bytes = resp.bytes().await?;
        Ok(RawResponse {
            status,
            request_id,
            bytes,
        })
    }

    /// Execute with retries on transport failures and transient (429/5xx) statuses.
    async fn execute<P: Serialize>(&self, spec: &RequestSpec<'_, P>) -> Result<RawResponse, Error> {
        let url = format!(
            "{}{}",
            self.inner.base_url,
            substitute_path(spec.path, spec.path_params)
        );
        let (query, body) = split_params(spec.params, spec.query_keys)?;

        let is_write = matches!(spec.method, "POST" | "PATCH" | "PUT");
        // One idempotency key, reused across every retry of a mutating request.
        let idempotency_key = is_write.then(|| uuid::Uuid::new_v4().to_string());

        let max = self.inner.max_retries;
        let mut attempt = 0;
        loop {
            let result = self
                .send_once(
                    spec.method,
                    &url,
                    &query,
                    &body,
                    spec.content_type,
                    idempotency_key.as_deref(),
                )
                .await;

            match result {
                Ok(raw) if should_retry_status(raw.status) && attempt < max => {
                    attempt += 1;
                    tokio::time::sleep(backoff_delay(attempt)).await;
                }
                Ok(raw) => return Ok(raw),
                Err(e) if attempt < max => {
                    attempt += 1;
                    tokio::time::sleep(backoff_delay(attempt)).await;
                    // Surface the last error if the next attempt also fails by
                    // continuing the loop; the error is only returned at exhaustion.
                    let _ = e;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Turn a raw response into either the parsed JSON value or an [`Error`].
    fn read_value(&self, raw: RawResponse) -> Result<serde_json::Value, Error> {
        let success = (200..300).contains(&raw.status);
        if raw.bytes.is_empty() {
            return if success {
                Ok(serde_json::Value::Null)
            } else {
                Err(Error::Unexpected {
                    status: raw.status,
                    request_id: raw.request_id,
                    body: String::new(),
                })
            };
        }
        let value: serde_json::Value = match serde_json::from_slice(&raw.bytes) {
            Ok(v) => v,
            Err(_) if success => return Ok(serde_json::Value::Null),
            Err(_) => {
                return Err(Error::Unexpected {
                    status: raw.status,
                    request_id: raw.request_id,
                    body: String::from_utf8_lossy(&raw.bytes).into_owned(),
                });
            }
        };

        let is_error_body = value.get("object").and_then(|o| o.as_str()) == Some("error");
        if success && !is_error_body {
            Ok(value)
        } else {
            Err(Error::Api(Box::new(api_error_from_response(
                raw.status,
                raw.request_id,
                &value,
            ))))
        }
    }

    /// Send a request and deserialize the JSON response into `T`.
    pub(crate) async fn request_json<T: DeserializeOwned, P: Serialize>(
        &self,
        spec: RequestSpec<'_, P>,
    ) -> Result<T, Error> {
        let raw = self.execute(&spec).await?;
        let value = self.read_value(raw)?;
        Ok(serde_json::from_value(value)?)
    }

    /// Send a request and return the raw bytes of a binary response.
    pub(crate) async fn request_bytes<P: Serialize>(
        &self,
        spec: RequestSpec<'_, P>,
    ) -> Result<bytes::Bytes, Error> {
        let raw = self.execute(&spec).await?;
        if (200..300).contains(&raw.status) {
            return Ok(raw.bytes);
        }
        let value = serde_json::from_slice(&raw.bytes).unwrap_or(serde_json::Value::Null);
        Err(Error::Api(Box::new(api_error_from_response(
            raw.status,
            raw.request_id,
            &value,
        ))))
    }

    /// Send a list request and return one page.
    pub(crate) async fn request_page<T: DeserializeOwned, P: Serialize>(
        &self,
        spec: RequestSpec<'_, P>,
    ) -> Result<crate::Page<T>, Error> {
        self.request_json(spec).await
    }

    /// Open a streaming list request and yield one deserialized `T` per line.
    ///
    /// The server keeps the response open and writes newline-delimited JSON, one
    /// object per line, interspersed with whitespace-only heartbeat writes to
    /// keep the connection alive. This reads the body incrementally — buffering
    /// across chunk boundaries — and skips blank lines. It does not retry: a
    /// dropped connection ends the stream rather than replaying events.
    pub(crate) fn request_stream<'a, T: DeserializeOwned + 'static, P: Serialize>(
        &self,
        spec: RequestSpec<'a, P>,
    ) -> Result<impl futures::Stream<Item = Result<T, Error>> + use<T, P>, Error> {
        // Resolve path/query eagerly so the returned stream owns its inputs and
        // doesn't borrow `spec` (and the caller's `params`) past this call.
        let url = format!(
            "{}{}",
            self.inner.base_url,
            substitute_path(spec.path, spec.path_params)
        );
        let (mut query, _body) = split_params(spec.params, spec.query_keys)?;
        // Force streaming mode regardless of what the caller passed.
        query.retain(|(k, _)| k != "stream");
        query.push(("stream".to_owned(), "true".to_owned()));

        Ok(self.clone().stream_lines(url, query))
    }

    /// Drive a long-lived newline-delimited JSON response, yielding one `T` per
    /// non-blank line. Owns its inputs so the stream is `'static`.
    fn stream_lines<T: DeserializeOwned + 'static>(
        self,
        url: String,
        query: Vec<(String, String)>,
    ) -> impl futures::Stream<Item = Result<T, Error>> + 'static {
        use futures::StreamExt;

        async_stream::try_stream! {
            let resp = self
                .inner
                .http
                .get(&url)
                .bearer_auth(&self.inner.api_key)
                .header("api-version", &self.inner.api_version)
                .query(&query)
                .send()
                .await?;

            let status = resp.status().as_u16();
            if !(200..300).contains(&status) {
                let request_id = request_id_from(resp.headers());
                let bytes = resp.bytes().await?;
                let value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
                Err(Error::Api(Box::new(api_error_from_response(
                    status, request_id, &value,
                ))))?;
                return;
            }

            let mut body = resp.bytes_stream();
            let mut buf: Vec<u8> = Vec::new();
            while let Some(chunk) = body.next().await {
                buf.extend_from_slice(&chunk?);
                // Drain every complete line; keep any trailing partial line buffered.
                while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=nl).collect();
                    let text = std::str::from_utf8(&line).unwrap_or("").trim();
                    if text.is_empty() {
                        continue; // heartbeat / blank line
                    }
                    yield serde_json::from_str::<T>(text)?;
                }
            }
        }
    }

    /// Build a [`crate::Paginator`] for a list endpoint from its params.
    pub(crate) fn paginator<T: DeserializeOwned + 'static, P: Serialize>(
        &self,
        spec: RequestSpec<'_, P>,
    ) -> Result<crate::Paginator<T>, Error> {
        let path = substitute_path(spec.path, spec.path_params);
        let (query, _body) = split_params(spec.params, spec.query_keys)?;
        Ok(crate::Paginator::new(
            self.clone(),
            spec.method,
            path,
            query,
        ))
    }

    /// Fetch a page from a prebuilt path+query (used by the paginator to advance
    /// the `starting_after` cursor).
    pub(crate) async fn request_page_raw<T: DeserializeOwned>(
        &self,
        method: &'static str,
        path: String,
        query: Vec<(String, String)>,
    ) -> Result<crate::Page<T>, Error> {
        let url = format!("{}{}", self.inner.base_url, path);
        let raw = self
            .send_once(
                method,
                &url,
                &query,
                &serde_json::Value::Null,
                "application/json",
                None,
            )
            .await?;
        let value = self.read_value(raw)?;
        Ok(serde_json::from_value(value)?)
    }
}

/// Build a multipart form from a JSON object. Fields serialized as a JSON array
/// of byte values become file parts; everything else becomes a text part.
fn build_multipart(body: &serde_json::Value) -> reqwest::multipart::Form {
    let mut form = reqwest::multipart::Form::new();
    let serde_json::Value::Object(map) = body else {
        return form;
    };
    for (key, value) in map {
        match as_byte_vec(value) {
            Some(bytes) => {
                form = form.part(
                    key.clone(),
                    reqwest::multipart::Part::bytes(bytes).file_name(key.clone()),
                );
            }
            None => {
                let text = match value {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                form = form.text(key.clone(), text);
            }
        }
    }
    form
}

/// Interpret a JSON array of small non-negative integers as raw bytes.
fn as_byte_vec(value: &serde_json::Value) -> Option<Vec<u8>> {
    let arr = value.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut bytes = Vec::with_capacity(arr.len());
    for v in arr {
        let n = v.as_u64()?;
        if n > 255 {
            return None;
        }
        bytes.push(n as u8);
    }
    Some(bytes)
}
