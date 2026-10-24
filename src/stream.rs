//! Event streams that reconnect after they drop.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::client::Client;
use crate::error::{Error, api_error_from_response, request_id_from};

/// Three missed heartbeats (the server sends one every 10 seconds).
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Replaces the client's whole-request timeout, which would otherwise end every stream.
const CONNECTION_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_RECONNECT_DELAY: Duration = Duration::from_secs(30);
/// How far before the last yielded item a catch-up looks, for items that committed after it.
const CATCH_UP_OVERLAP_MS: i64 = 5_000;
const CATCH_UP_PAGE_SIZE: &str = "100";
const SEEN_LIMIT: usize = 1_000;

impl Client {
    /// Yield one `T` per line of a newline-delimited JSON stream, skipping
    /// heartbeats. If the connection drops, reconnect with backoff and list the
    /// items created while it was down, skipping any already yielded.
    pub(crate) fn reconnecting_stream<T: DeserializeOwned + 'static>(
        self,
        url: String,
        query: Vec<(String, String)>,
    ) -> impl futures::Stream<Item = Result<T, Error>> + 'static {
        async_stream::stream! {
            let mut progress: Option<StreamProgress> = None;
            let mut failures = 0;
            loop {
                let opened_at = Instant::now();
                let mut healthy = false;
                // `None` when the connection closed or stalled without an error.
                let failure: Option<Error> = 'connection: {
                    let resp = match self.open_stream(&url, &query).await {
                        Ok(Some(resp)) => resp,
                        Ok(None) => break 'connection None,
                        Err(e) => break 'connection Some(e),
                    };
                    let mut missed = Vec::new();
                    let progress = match &mut progress {
                        Some(progress) => {
                            if let Err(e) = self.catch_up(&url, &query, progress, &mut missed).await {
                                break 'connection Some(e);
                            }
                            progress
                        }
                        None => progress.insert(StreamProgress::new(&query, server_time_ms(&resp))),
                    };
                    for value in missed.into_iter().rev() {
                        if !progress.accept(&value) {
                            continue;
                        }
                        healthy = true;
                        yield serde_json::from_value::<T>(value).map_err(Error::from);
                        if progress.done() {
                            return;
                        }
                    }

                    let mut body = resp.bytes_stream();
                    let mut buf: Vec<u8> = Vec::new();
                    loop {
                        let chunk = match tokio::time::timeout(IDLE_TIMEOUT, body.next()).await {
                            Ok(Some(Ok(chunk))) => chunk,
                            Ok(Some(Err(e))) => break 'connection Some(e.into()),
                            Ok(None) | Err(_) => break 'connection None,
                        };
                        buf.extend_from_slice(&chunk);
                        // Drain every complete line; keep any trailing partial line buffered.
                        while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                            let line: Vec<u8> = buf.drain(..=nl).collect();
                            let text = std::str::from_utf8(&line).unwrap_or("").trim();
                            if text.is_empty() {
                                continue;
                            }
                            let value: Value = match serde_json::from_str(text) {
                                Ok(value) => value,
                                Err(e) => break 'connection Some(e.into()),
                            };
                            if !progress.accept(&value) {
                                continue;
                            }
                            healthy = true;
                            yield serde_json::from_value::<T>(value).map_err(Error::from);
                            if progress.done() {
                                return;
                            }
                        }
                    }
                };

                if let Some(e) = failure
                    && (progress.is_none() || !is_retryable(&e))
                {
                    yield Err(e);
                    return;
                }
                if healthy || opened_at.elapsed() >= IDLE_TIMEOUT {
                    failures = 0;
                }
                tokio::time::sleep(reconnect_delay(failures)).await;
                failures += 1;
            }
        }
    }

    /// Open the stream, or `None` if the server didn't answer in time.
    async fn open_stream(
        &self,
        url: &str,
        query: &[(String, String)],
    ) -> Result<Option<reqwest::Response>, Error> {
        let send = self
            .inner
            .http
            .get(url)
            .bearer_auth(&self.inner.api_key)
            .header("api-version", &self.inner.api_version)
            .query(query)
            .timeout(CONNECTION_LIFETIME)
            .send();
        let Ok(resp) = tokio::time::timeout(IDLE_TIMEOUT, send).await else {
            return Ok(None);
        };
        let resp = resp?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(Some(resp));
        }
        let request_id = request_id_from(resp.headers());
        let bytes = resp.bytes().await?;
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Err(Error::Api(Box::new(api_error_from_response(
            status, request_id, &value,
        ))))
    }

    /// Append the items created since `progress` left off, newest first.
    async fn catch_up(
        &self,
        url: &str,
        query: &[(String, String)],
        progress: &StreamProgress,
        missed: &mut Vec<Value>,
    ) -> Result<(), Error> {
        let mut cursor: Option<String> = None;
        loop {
            let page_query = progress.catch_up_query(query, cursor.as_deref());
            let raw = self
                .send_once(
                    "GET",
                    url,
                    &page_query,
                    &Value::Null,
                    "application/json",
                    None,
                )
                .await?;
            let page = self.read_value(raw)?;
            match progress.take_page(&page, missed) {
                Some(next) => cursor = Some(next),
                None => return Ok(()),
            }
        }
    }
}

/// What a stream has yielded, so a reconnect can resume after it.
struct StreamProgress {
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
    connected_at: i64,
    last_created_at: Option<i64>,
    delivered: usize,
    limit: Option<usize>,
}

impl StreamProgress {
    fn new(query: &[(String, String)], connected_at: i64) -> Self {
        let limit = query
            .iter()
            .find(|(k, _)| k == "limit")
            .and_then(|(_, v)| v.parse().ok());
        Self {
            seen: HashSet::new(),
            seen_order: VecDeque::new(),
            connected_at,
            last_created_at: None,
            delivered: 0,
            limit,
        }
    }

    /// Record `value` as yielded, unless it already was.
    fn accept(&mut self, value: &Value) -> bool {
        if let Some(id) = value.get("id").and_then(Value::as_str) {
            if !self.seen.insert(id.to_owned()) {
                return false;
            }
            self.seen_order.push_back(id.to_owned());
            if self.seen_order.len() > SEEN_LIMIT
                && let Some(oldest) = self.seen_order.pop_front()
            {
                self.seen.remove(&oldest);
            }
        }
        if let Some(created_at) = value.get("created_at").and_then(Value::as_i64) {
            self.last_created_at = Some(
                self.last_created_at
                    .map_or(created_at, |last| last.max(created_at)),
            );
        }
        self.delivered += 1;
        true
    }

    fn done(&self) -> bool {
        self.limit.is_some_and(|limit| self.delivered >= limit)
    }

    fn catch_up_query(
        &self,
        query: &[(String, String)],
        starting_after: Option<&str>,
    ) -> Vec<(String, String)> {
        let mut page_query: Vec<(String, String)> = query
            .iter()
            .filter(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "stream" | "limit" | "starting_after" | "ending_before"
                )
            })
            .cloned()
            .collect();
        page_query.push(("limit".to_owned(), CATCH_UP_PAGE_SIZE.to_owned()));
        if let Some(cursor) = starting_after {
            page_query.push(("starting_after".to_owned(), cursor.to_owned()));
        }
        page_query
    }

    /// Append a newest-first page's missed items to `missed`. Returns the
    /// cursor for the next page, or `None` once caught up.
    fn take_page(&self, page: &Value, missed: &mut Vec<Value>) -> Option<String> {
        let floor = match self.last_created_at {
            Some(last) => last - CATCH_UP_OVERLAP_MS,
            None => self.connected_at,
        };
        let items = page.get("items").and_then(Value::as_array)?;
        for item in items {
            if item.get("created_at").and_then(Value::as_i64).unwrap_or(0) < floor {
                return None;
            }
            missed.push(item.clone());
        }
        if page.get("has_more").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        items.last()?.get("id")?.as_str().map(str::to_owned)
    }
}

fn is_retryable(error: &Error) -> bool {
    let status = match error {
        Error::Transport(_) => return true,
        Error::Api(api) => api.status,
        Error::Unexpected { status, .. } => *status,
        _ => return false,
    };
    status == 408 || status == 429 || status >= 500
}

fn server_time_ms(resp: &reqwest::Response) -> i64 {
    let time = resp
        .headers()
        .get(reqwest::header::DATE)
        .and_then(|date| date.to_str().ok())
        .and_then(|date| httpdate::parse_http_date(date).ok())
        .unwrap_or_else(SystemTime::now);
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn reconnect_delay(failures: u32) -> Duration {
    let delay = (Duration::from_secs(1) * 2u32.saturating_pow(failures)).min(MAX_RECONNECT_DELAY);
    let jitter = 0.5 + (uuid::Uuid::new_v4().as_u128() % 1_000) as f64 / 2_000.0;
    delay.mul_f64(jitter)
}
