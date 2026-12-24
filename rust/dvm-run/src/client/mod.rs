//! The connection to dvm.run's API: its address, the key every request
//! bears, and what a refusal means.

use std::sync::Arc;
use std::time::Duration;

use dvm_api::ApiError;
use reqwest::header::HeaderMap;
use reqwest::{Method, RequestBuilder, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[cfg(not(target_arch = "wasm32"))]
mod credentials;
#[cfg(not(target_arch = "wasm32"))]
mod login;
use crate::error::{Error, Result};
use crate::runtime::sleep;
#[cfg(not(target_arch = "wasm32"))]
pub use credentials::{credentials_path, save_key};
#[cfg(not(target_arch = "wasm32"))]
pub use login::{LoggedIn, login};

pub const DEFAULT_API_URL: &str = "https://api.dvm.run";

/// The controller answers a `?newer_than=` read within 30 s, and keeps a
/// quiet event stream alive with comments more often than this.
const QUIET_LIMIT: Duration = Duration::from_secs(60);
const UPLOAD_LIMIT: Duration = Duration::from_secs(15 * 60);
const RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];
const MAX_RETRY_AFTER: Duration = Duration::from_secs(5);

/// dvm.run's API, at an address, as the user whose key it bears. Cheap to
/// clone: clones share their connections.
#[derive(Clone, Debug)]
pub struct Client {
    inner: Arc<Controller>,
}

#[derive(Debug)]
pub struct Controller {
    url: String,
    api: String,
    key: Option<String>,
    http: reqwest::Client,
}

pub(crate) type Query<'a> = &'a [(&'a str, String)];

impl Client {
    /// dvm.run at `DVM_API_URL`, else `https://api.dvm.run`, with the key
    /// in `DVM_API_KEY`, else the one `dvm login` saved for it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_env() -> Result<Self> {
        Self::from_env_at(None)
    }

    /// Use the configured key for the given endpoint, defaulting to `DVM_API_URL`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_env_at(api_url: Option<&str>) -> Result<Self> {
        let api_url = api_url_of(api_url);
        let key = match std::env::var("DVM_API_KEY") {
            Ok(key) if !key.is_empty() => Some(key),
            _ => credentials::saved_key(&api_url)?,
        };
        let key = key.ok_or_else(|| Error::NoApiKey {
            api_url: api_url.clone(),
        })?;
        Ok(Self::new(api_url, key))
    }

    /// dvm.run at `api_url`, with `api_key`.
    pub fn new(api_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self::with_key(api_url.into(), Some(api_key.into()))
    }

    /// Use the browser's session at `api_url`, or start a terminal login.
    pub fn anonymous(api_url: impl Into<String>) -> Self {
        Self::with_key(api_url.into(), None)
    }

    pub(crate) fn with_key(api_url: String, key: Option<String>) -> Self {
        let url = api_url.trim_end_matches('/').to_owned();
        Self {
            inner: Arc::new(Controller {
                api: format!("{url}/api"),
                url,
                key,
                http: reqwest::Client::new(),
            }),
        }
    }

    pub(crate) fn controller(&self) -> Arc<Controller> {
        Arc::clone(&self.inner)
    }
}

impl std::ops::Deref for Client {
    type Target = Controller;
    fn deref(&self) -> &Controller {
        &self.inner
    }
}

impl Controller {
    /// The dvm.run it calls.
    pub fn api_url(&self) -> &str {
        &self.url
    }

    /// The answer's JSON; an empty answer is `null`.
    pub(crate) async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: Query<'_>,
        body: Option<&impl Serialize>,
    ) -> Result<T> {
        let idempotent = matches!(method, Method::GET | Method::PUT | Method::DELETE);
        self.send_json(method, path, query, body, idempotent).await
    }

    pub(crate) async fn json_idempotent<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: Query<'_>,
        body: Option<&impl Serialize>,
    ) -> Result<T> {
        self.send_json(method, path, query, body, true).await
    }

    async fn send_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: Query<'_>,
        body: Option<&impl Serialize>,
        idempotent: bool,
    ) -> Result<T> {
        let encoded = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|error| Error::Unexpected(format!("{path}'s body: {error}")))?;
        let payload = encoded.as_deref().map(|bytes| ("application/json", bytes));
        let bytes = self.send(method, path, query, payload, idempotent).await?;
        let slice = if bytes.is_empty() {
            &b"null"[..]
        } else {
            &bytes
        };
        serde_json::from_slice(slice)
            .map_err(|error| Error::Unexpected(format!("{path}'s answer: {error}")))
    }

    pub(crate) async fn get_bytes(&self, path: &str, query: Query<'_>) -> Result<Vec<u8>> {
        self.send(Method::GET, path, query, None, true).await
    }

    pub(crate) async fn input(
        &self,
        path: &str,
        input: &dvm_api::SandboxInput,
        body: &[u8],
        unanswered: &mut bool,
    ) -> Result<dvm_api::SandboxInputState> {
        let query = [("offset", input.offset.to_string())];
        let bytes = self
            .attempts(
                Method::POST,
                path,
                &query,
                Some(("application/octet-stream", body)),
                true,
                unanswered,
            )
            .await?;
        serde_json::from_slice(&bytes)
            .map_err(|error| Error::Unexpected(format!("{path}'s answer: {error}")))
    }

    pub(crate) async fn output_after(
        &self,
        path: &str,
        offset: u64,
        stderr_offset: u64,
    ) -> Result<dvm_api::OutputAfter> {
        let query = [
            ("offset", offset.to_string()),
            ("stderr_offset", stderr_offset.to_string()),
        ];
        self.output_page(path, &query).await
    }

    /// What the run has written so far: the first page at once, then the
    /// rest of what each page stopped short of.
    pub(crate) async fn output(&self, path: &str) -> Result<dvm_api::RunOutput> {
        let mut page = self.output_page(path, &[]).await?;
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        loop {
            stdout.extend_from_slice(page.output.stdout.bytes());
            stderr.extend_from_slice(page.output.stderr.bytes());
            if !page.cut {
                return Ok(dvm_api::RunOutput {
                    stdout: dvm_api::ByteChunk::new(stdout),
                    stderr: dvm_api::ByteChunk::new(stderr),
                });
            }
            page = self
                .output_after(path, stdout.len() as u64, stderr.len() as u64)
                .await?;
        }
    }

    async fn output_page(&self, path: &str, query: Query<'_>) -> Result<dvm_api::OutputAfter> {
        let bytes = self.send(Method::GET, path, query, None, true).await?;
        dvm_api::OutputAfter::from_frame(&bytes)
            .map_err(|error| Error::Unexpected(format!("{path}'s answer: {error}")))
    }

    fn request(&self, method: Method, path: &str, query: Query<'_>) -> RequestBuilder {
        self.authorized(
            self.http.request(method, format!("{}{path}", self.api)),
            query,
        )
    }

    fn authorized(&self, request: RequestBuilder, query: Query<'_>) -> RequestBuilder {
        let request = if query.is_empty() {
            request
        } else {
            request.query(query)
        };
        match &self.key {
            Some(key) => request.bearer_auth(key),
            #[cfg(target_arch = "wasm32")]
            None => request.fetch_credentials_include(),
            #[cfg(not(target_arch = "wasm32"))]
            None => request,
        }
    }

    pub(crate) async fn event_stream(
        &self,
        output: Option<dvm_api::RunId>,
    ) -> Result<reqwest::Response> {
        let path = dvm_api::ControllerEvent::path(output);
        let events = self.http.get(format!("{}{path}", self.url));
        accepted(self.authorized(events, &[]), &path).await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn download(&self, path: &str) -> Result<reqwest::Response> {
        accepted(self.request(Method::GET, path, &[]), path).await
    }

    pub(crate) async fn upload<T: DeserializeOwned>(
        &self,
        path: &str,
        query: Query<'_>,
        body: Vec<u8>,
    ) -> Result<T> {
        let request = self
            .request(Method::POST, path, query)
            .timeout(UPLOAD_LIMIT)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(body);
        let answer = accepted(request, path).await?.json().await;
        answer.map_err(|error| Error::Unexpected(format!("{path}'s answer: {error}")))
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: Query<'_>,
        body: Option<(&'static str, &[u8])>,
        idempotent: bool,
    ) -> Result<Vec<u8>> {
        self.attempts(method, path, query, body, idempotent, &mut false)
            .await
    }

    /// Sets `unanswered` when an attempt may have been taken without its
    /// answer reaching us.
    async fn attempts(
        &self,
        method: Method,
        path: &str,
        query: Query<'_>,
        body: Option<(&'static str, &[u8])>,
        idempotent: bool,
        unanswered: &mut bool,
    ) -> Result<Vec<u8>> {
        for delay in RETRY_DELAYS
            .into_iter()
            .map(Some)
            .chain(std::iter::once(None))
        {
            let mut request = self
                .request(method.clone(), path, query)
                .timeout(QUIET_LIMIT);
            if let Some((content_type, payload)) = body {
                request = request
                    .header(reqwest::header::CONTENT_TYPE, content_type)
                    .body(payload.to_vec());
            }
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) => {
                    *unanswered |= !unsent(&error);
                    if let Some(delay) = delay
                        && retryable_error(&error, idempotent, true)
                    {
                        sleep(delay).await;
                        continue;
                    }
                    return Err(Error::network(
                        format!("couldn't reach {}{path}", self.api),
                        error,
                    ));
                }
            };
            let status = response.status();
            let retry_after = retry_after_delay(response.headers());
            let bytes = match response.bytes().await {
                Ok(bytes) => bytes,
                Err(error) => {
                    *unanswered = true;
                    if let Some(delay) = delay
                        && retryable_error(&error, idempotent, false)
                    {
                        sleep(delay).await;
                        continue;
                    }
                    return Err(Error::network(format!("reading {path}"), error));
                }
            };
            *unanswered |= matches!(status.as_u16(), 502..=504);
            if !status.is_success()
                && let Some(delay) = delay
                && retryable_status(status.as_u16(), idempotent)
            {
                let wait = retry_after.map_or(delay, |hint| hint.max(delay).min(MAX_RETRY_AFTER));
                sleep(wait).await;
                continue;
            }
            if status.is_success() {
                return Ok(bytes.to_vec());
            }
            return Err(refusal(status, &bytes));
        }
        unreachable!()
    }
}

async fn accepted(request: RequestBuilder, path: &str) -> Result<reqwest::Response> {
    let response = request
        .send()
        .await
        .map_err(|error| Error::network(format!("couldn't reach {path}"), error))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| Error::network(format!("reading {path}"), error))?;
    Err(refusal(status, &bytes))
}

fn unsent(error: &reqwest::Error) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let connect = error.is_connect();
    #[cfg(target_arch = "wasm32")]
    let connect = false;
    error.is_builder() || connect
}

fn retryable_error(error: &reqwest::Error, idempotent: bool, sending: bool) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let before_send = sending && error.is_connect();
    #[cfg(target_arch = "wasm32")]
    let before_send = {
        let _ = sending;
        false
    };
    !error.is_builder() && (idempotent || before_send)
}

fn retryable_status(status: u16, idempotent: bool) -> bool {
    matches!(status, 408 | 429) || (idempotent && matches!(status, 502..=504))
}

fn retry_after_delay(headers: &HeaderMap) -> Option<Duration> {
    headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

fn refusal(status: StatusCode, bytes: &[u8]) -> Error {
    if let Ok(refusal) = serde_json::from_slice::<dvm_api::FileRefusal>(bytes) {
        return Error::File {
            status: status.as_u16(),
            refusal,
        };
    }
    if let Ok(refusal) = serde_json::from_slice::<dvm_api::StopRefusal>(bytes) {
        return Error::Stop {
            status: status.as_u16(),
            refusal,
        };
    }
    Error::refusal(status.as_u16(), refusal_reason(status, bytes))
}

fn refusal_reason(status: StatusCode, bytes: &[u8]) -> String {
    if let Ok(refusal) = serde_json::from_slice::<ApiError>(bytes) {
        return refusal.message;
    }
    let text = String::from_utf8_lossy(bytes);
    if text.is_empty() {
        status.canonical_reason().unwrap_or("").to_owned()
    } else {
        text.into_owned()
    }
}

/// dvm.run's address: `given`, else `DVM_API_URL`, else dvm.run's.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn api_url_of(given: Option<&str>) -> String {
    let from_environment = std::env::var("DVM_API_URL").ok();
    let url = given
        .filter(|url| !url.is_empty())
        .or(from_environment.as_deref().filter(|url| !url.is_empty()))
        .unwrap_or(DEFAULT_API_URL);
    url.trim_end_matches('/').to_owned()
}
