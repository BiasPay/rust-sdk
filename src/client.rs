//! The Bias API client.

use std::sync::Arc;
use std::time::Duration;

/// An asynchronous client for the Bias API.
///
/// Construct once and clone freely — clones share the same connection pool and
/// configuration (a clone is a single atomic reference-count bump).
///
/// ```no_run
/// # async fn demo() -> biaspay::Result<()> {
/// let client = biaspay::Client::new("sk_test_123");
/// let customers = client.customers().list(biaspay::CustomerListParams::builder().build()).await?;
/// # let _ = customers;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Client {
    pub(crate) inner: Arc<Inner>,
}

#[derive(Debug)]
pub(crate) struct Inner {
    pub(crate) http: reqwest::Client,
    pub(crate) base_url: String,
    pub(crate) api_key: String,
    pub(crate) api_version: String,
    pub(crate) max_retries: usize,
}

const DEFAULT_BASE_URL: &str = "https://api.biaspay.com";
const DEFAULT_API_VERSION: &str = "2025-07-01";
const USER_AGENT: &str = concat!("biaspay-rust/", env!("CARGO_PKG_VERSION"));

impl Client {
    /// Create a client with the default configuration and the given API key.
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::builder()
            .api_key(api_key)
            .build()
            .expect("default client configuration is always valid")
    }

    /// Start building a client with custom configuration.
    pub fn builder() -> ClientBuilder {
        ClientBuilder::default()
    }
}

/// Builder for a [`Client`].
#[derive(Debug, Default)]
pub struct ClientBuilder {
    api_key: Option<String>,
    base_url: Option<String>,
    api_version: Option<String>,
    timeout: Option<Duration>,
    max_retries: Option<usize>,
    http: Option<reqwest::Client>,
}

impl ClientBuilder {
    /// The secret API key used to authenticate requests.
    pub fn api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    /// Override the API base URL (defaults to `https://api.biaspay.com`).
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    /// Pin a specific API version (sent as the `api-version` header).
    pub fn api_version(mut self, api_version: impl Into<String>) -> Self {
        self.api_version = Some(api_version.into());
        self
    }

    /// Per-request timeout (applies to each attempt).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Maximum number of automatic retries for transient failures (429/5xx).
    pub fn max_retries(mut self, max_retries: usize) -> Self {
        self.max_retries = Some(max_retries);
        self
    }

    /// Supply a preconfigured `reqwest::Client` (proxies, custom TLS, etc.).
    pub fn http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Some(http);
        self
    }

    /// Build the [`Client`].
    pub fn build(self) -> crate::Result<Client> {
        let api_key = self.api_key.unwrap_or_default();
        let timeout = self.timeout.unwrap_or(Duration::from_secs(30));
        let http = match self.http {
            Some(http) => http,
            None => reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(timeout)
                .build()?,
        };
        Ok(Client {
            inner: Arc::new(Inner {
                http,
                base_url: self.base_url.unwrap_or_else(|| DEFAULT_BASE_URL.to_owned()),
                api_key,
                api_version: self
                    .api_version
                    .unwrap_or_else(|| DEFAULT_API_VERSION.to_owned()),
                max_retries: self.max_retries.unwrap_or(2),
            }),
        })
    }
}
