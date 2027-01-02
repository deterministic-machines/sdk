//! The connection to dvm.run's API: its address, the key every request
//! bears, and what a refusal means.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use dvm_api::ApiError;
use futures_util::future::{Either, select};
use futures_util::{Stream, StreamExt, TryStreamExt, stream};
use reqwest::header::HeaderMap;
use reqwest::{Method, RequestBuilder, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[cfg(not(target_arch = "wasm32"))]
mod credentials;
#[cfg(not(target_arch = "wasm32"))]
mod login;
use crate::error::{Error, Result};
use crate::runtime::{Task, sleep, within};
#[cfg(not(target_arch = "wasm32"))]
pub use credentials::{credentials_path, save_key};
#[cfg(not(target_arch = "wasm32"))]
pub use login::{LoggedIn, login};

pub const DEFAULT_API_URL: &str = "https://api.dvm.run";

/// How long an answer may take to begin, and then pause. The controller answers
/// a `?newer_than=` read within 30 s, and keeps a quiet event stream alive with
/// comments more often than this.
const QUIET_LIMIT: Duration = Duration::from_secs(60);
const UPLOAD_LIMIT: Duration = Duration::from_secs(15 * 60);
const RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];
const OUTAGE_PAUSE: Duration = Duration::from_secs(1);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(5);
/// What an answer that never came means, of what isn't asked again.
pub(crate) const MAY_BE_DONE: &str = "it may have been done";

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

/// What a request sends, as what, and how long that and the wait for the answer
/// may take.
#[derive(Clone)]
pub(crate) struct Payload {
    content_type: &'static str,
    bytes: Bytes,
    limit: Duration,
}

impl Payload {
    fn bytes(bytes: Vec<u8>) -> Self {
        Self {
            content_type: "application/octet-stream",
            bytes: bytes.into(),
            limit: QUIET_LIMIT,
        }
    }

    pub(crate) fn json(path: &str, body: &impl Serialize) -> Result<Self> {
        let bytes = serde_json::to_vec(body)
            .map_err(|error| Error::Unexpected(format!("{path}'s body: {error}")))?;
        Ok(Self {
            content_type: "application/json",
            ..Self::bytes(bytes)
        })
    }
}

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
        let idempotent = matches!(method, Method::GET | Method::PUT);
        self.send_json(method, path, query, body, idempotent).await
    }

    /// Deletes what's at `path`. If an attempt's answer was lost, that it's
    /// gone by the next one means that it was deleted.
    pub(crate) async fn delete(&self, path: &str) -> Result<()> {
        let mut unanswered = false;
        let answer = self
            .attempts(Method::DELETE, path, &[], None, true, &mut unanswered)
            .await;
        match answer {
            Err(Error::NotFound { .. }) if unanswered => Ok(()),
            answer => answer.map(drop),
        }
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
        let payload = body.map(|body| Payload::json(path, body)).transpose()?;
        let bytes = self.send(method, path, query, payload, idempotent).await?;
        let slice = if bytes.is_empty() {
            &b"null"[..]
        } else {
            &bytes
        };
        parsed(path, slice)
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
                Some(Payload::bytes(body.to_vec())),
                true,
                unanswered,
            )
            .await?;
        parsed(path, &bytes)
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
        following: dvm_api::Following,
    ) -> Result<impl Stream<Item = Result<Vec<u8>>> + use<>> {
        let path = "/api/events";
        let events = self.http.get(format!("{}{path}", self.url));
        arriving(self.authorized(events.query(&following), &[]), path).await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn download(
        &self,
        path: &str,
    ) -> Result<impl Stream<Item = Result<Vec<u8>>> + use<>> {
        arriving(self.request(Method::GET, path, &[]), path).await
    }

    /// Asks at `path` for a machine, through an outage of up to a minute. The
    /// request has a key of its own, so that it makes one however often it's
    /// sent.
    pub(crate) async fn make<T: DeserializeOwned>(
        &self,
        path: &str,
        query: Query<'_>,
        body: Payload,
    ) -> Result<T> {
        let query = [query, &[request_key()?]].concat();
        let bytes = self.repeated(path, &query, Some(body), &mut false).await?;
        parsed(path, &bytes)
    }

    /// What a `POST` that's safe to repeat is answered, sent again through an
    /// outage of up to a minute. Sets `unanswered` as [`Self::attempts`] does.
    pub(crate) async fn repeated(
        &self,
        path: &str,
        query: Query<'_>,
        body: Option<Payload>,
        unanswered: &mut bool,
    ) -> Result<Vec<u8>> {
        let mut patience = Patience::default();
        loop {
            let answer = self
                .attempts(Method::POST, path, query, body.clone(), true, unanswered)
                .await;
            match answer {
                Err(error) if is_outage(&error) => {
                    let waited = patience.after(error).await;
                    waited.map_err(|error| match *unanswered {
                        true => error.meaning(MAY_BE_DONE),
                        false => error,
                    })?;
                }
                answer => return answer,
            }
        }
    }

    /// As [`Self::make`], of what's in `body`, which may take long to send.
    pub(crate) async fn make_from<T: DeserializeOwned>(
        &self,
        path: &str,
        query: Query<'_>,
        body: Vec<u8>,
    ) -> Result<T> {
        let payload = Payload {
            limit: UPLOAD_LIMIT,
            ..Payload::bytes(body)
        };
        within(UPLOAD_LIMIT, self.make(path, query, payload))
            .await
            .unwrap_or_else(|| Err(silent(path, UPLOAD_LIMIT).meaning(MAY_BE_DONE)))
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: Query<'_>,
        body: Option<Payload>,
        idempotent: bool,
    ) -> Result<Vec<u8>> {
        let mut unanswered = false;
        let answer = self
            .attempts(method, path, query, body, idempotent, &mut unanswered)
            .await;
        answer.map_err(|error| match unanswered && !idempotent {
            true => error.meaning(MAY_BE_DONE),
            false => error,
        })
    }

    /// Sets `unanswered` when an attempt may have been taken without its
    /// answer reaching us.
    async fn attempts(
        &self,
        method: Method,
        path: &str,
        query: Query<'_>,
        body: Option<Payload>,
        idempotent: bool,
        unanswered: &mut bool,
    ) -> Result<Vec<u8>> {
        for delay in RETRY_DELAYS
            .into_iter()
            .map(Some)
            .chain(std::iter::once(None))
        {
            let mut request = self.request(method.clone(), path, query);
            if let Some(payload) = &body {
                request = request
                    .header(reqwest::header::CONTENT_TYPE, payload.content_type)
                    .body(payload.bytes.clone());
            }
            let limit = body.as_ref().map_or(QUIET_LIMIT, |payload| payload.limit);
            let sent = within(limit, request.send()).await;
            let response = match sent.map_or(Err(None), |sent| sent.map_err(Some)) {
                Ok(response) => response,
                Err(error) => {
                    *unanswered |= !error.as_ref().is_some_and(unsent);
                    if let Some(delay) = delay
                        && retryable_error(error.as_ref(), idempotent)
                    {
                        sleep(delay).await;
                        continue;
                    }
                    return Err(Error::Network {
                        context: format!("couldn't reach {}{path}", self.api),
                        source: error.map(Arc::new),
                    });
                }
            };
            let status = response.status();
            let retry_after = retry_after_delay(response.headers());
            let bytes = match pieces(response, path).try_concat().await {
                Ok(bytes) => bytes,
                Err(error) => {
                    *unanswered = true;
                    if let Some(delay) = delay
                        && idempotent
                    {
                        sleep(delay).await;
                        continue;
                    }
                    return Err(error);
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
                return Ok(bytes);
            }
            return Err(refusal(status, &bytes));
        }
        unreachable!()
    }
}

/// Names a request that makes a machine: sent again with it, as after its answer
/// was lost, the request is answered with what it had made.
fn request_key() -> Result<(&'static str, String)> {
    let mut key = [0; 16];
    getrandom::fill(&mut key).map_err(|error| Error::Unexpected(error.to_string()))?;
    Ok(("key", format!("{:032x}", u128::from_ne_bytes(key))))
}

/// What `ask` is answered, asked again through an outage of up to a minute.
/// Every wait for what goes on at dvm.run asks through this, as it goes on
/// there all the same. `ask` must be safe to repeat.
pub async fn outlasting<T, F>(ask: impl Fn() -> F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    let mut patience = Patience::default();
    loop {
        match ask().await {
            Err(error) if is_outage(&error) => patience.after(error).await?,
            answer => return answer,
        }
    }
}

/// How long something is asked again for, from the first time that fails on: a
/// minute.
#[derive(Default)]
pub(crate) struct Patience(Option<Task<()>>);

impl Patience {
    /// Waits for when to ask again; `outage`, if that's no more.
    pub(crate) async fn after(&mut self, outage: Error) -> Result<()> {
        let limit = self.0.get_or_insert_with(|| Box::pin(sleep(QUIET_LIMIT)));
        match select(limit, pin!(sleep(OUTAGE_PAUSE))).await {
            Either::Left(_) => {
                let tried = format!("tried for {} s", QUIET_LIMIT.as_secs());
                Err(outage.meaning(&tried))
            }
            Either::Right(_) => Ok(()),
        }
    }
}

pub(crate) fn is_outage(error: &Error) -> bool {
    match error {
        Error::Network { .. } => true,
        Error::Refused { status, .. } => retryable_status(*status, true),
        _ => false,
    }
}

fn parsed<T: DeserializeOwned>(path: &str, answer: &[u8]) -> Result<T> {
    serde_json::from_slice(answer)
        .map_err(|error| Error::Unexpected(format!("{path}'s answer: {error}")))
}

/// The body of an accepted answer to `request`, as it arrives.
async fn arriving(
    request: RequestBuilder,
    path: &str,
) -> Result<impl Stream<Item = Result<Vec<u8>>> + use<>> {
    let response = within(QUIET_LIMIT, accepted(request, path))
        .await
        .unwrap_or_else(|| Err(silent(path, QUIET_LIMIT)))?;
    Ok(pieces(response, path))
}

/// The answer's body, however long it takes, unless it pauses for `QUIET_LIMIT`.
fn pieces(response: reqwest::Response, path: &str) -> impl Stream<Item = Result<Vec<u8>>> + use<> {
    let path = path.to_owned();
    stream::unfold(
        (Box::pin(response.bytes_stream()), path),
        |(mut bytes, path)| async {
            let piece = match within(QUIET_LIMIT, bytes.next()).await {
                Some(piece) => piece?
                    .map(Vec::from)
                    .map_err(|error| Error::network(format!("reading {path}"), error)),
                None => Err(silent(&path, QUIET_LIMIT)),
            };
            Some((piece, (bytes, path)))
        },
    )
}

fn silent(path: &str, limit: Duration) -> Error {
    Error::Network {
        context: format!("{path} was silent for {} s", limit.as_secs()),
        source: None,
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

/// Whether to send again after `error`, or after silence if there is none.
fn retryable_error(error: Option<&reqwest::Error>, idempotent: bool) -> bool {
    error.map_or(idempotent, |error| {
        !error.is_builder() && (idempotent || unsent(error))
    })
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
