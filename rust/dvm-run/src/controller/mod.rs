use dvm_api::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::Method;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

mod builds;
#[cfg(not(target_arch = "wasm32"))]
pub use builds::ArtifactDownload;

use crate::client::{Query, outlasting, request_key};
use crate::{Controller, Error, Result};

#[derive(Serialize, Deserialize)]
pub struct ScreenSize {
    pub size: u32,
}

fn optional(name: &'static str, value: Option<impl ToString>) -> Vec<(&'static str, String)> {
    value.into_iter().map(|v| (name, v.to_string())).collect()
}

fn file_path(id: SandboxId, stop: Option<u64>, file: FileNumber) -> String {
    match stop {
        Some(number) => format!("/sandboxes/{id}/inspection/stops/{number}/files/{file}"),
        None => format!("/sandboxes/{id}/files/{file}"),
    }
}

fn login_path(token: &str) -> Result<String> {
    if token.is_empty() || token == "." || token == ".." {
        return Err(Error::InvalidRequest {
            reason: "invalid login token".into(),
        });
    }
    Ok(format!(
        "/cli-logins/{}",
        utf8_percent_encode(token, NON_ALPHANUMERIC)
    ))
}

fn frame<T: DeserializeOwned>(bytes: &[u8]) -> Result<Frame<T>> {
    decode_frame(bytes).map_err(|error| Error::Unexpected(error.to_string()))
}

impl Controller {
    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.json(Method::GET, path, &[], None::<&()>).await
    }

    async fn post<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.json(Method::POST, path, &[], None::<&()>).await
    }

    pub async fn me(&self) -> Result<Account> {
        self.get("/me").await
    }
    pub async fn sign_out(&self) -> Result<()> {
        self.post("/auth/sign-out").await
    }
    pub async fn leave_waitlist_details(&self, details: &WaitlistDetails) -> Result<Waitlisted> {
        self.json(Method::PUT, "/waitlist", &[], Some(details))
            .await
    }
    pub async fn billing(&self) -> Result<Billing> {
        self.get("/billing").await
    }
    pub async fn checkout(&self) -> Result<BillingRedirect> {
        self.post("/billing/checkout").await
    }
    pub async fn billing_portal(&self) -> Result<BillingRedirect> {
        self.post("/billing/portal").await
    }
    pub async fn api_keys(&self) -> Result<Vec<ApiKey>> {
        self.get("/keys").await
    }
    pub async fn create_api_key(&self, name: String) -> Result<CreatedApiKey> {
        self.json(Method::POST, "/keys", &[], Some(&NewApiKey { name }))
            .await
    }
    pub async fn revoke_api_key(&self, id: i64) -> Result<()> {
        self.delete(&format!("/keys/{id}")).await
    }
    pub async fn ssh_access(&self) -> Result<SshAccess> {
        self.get("/ssh-keys").await
    }
    pub async fn github_ssh_keys(&self) -> Result<GitHubSshKeys> {
        self.get("/ssh-keys/github").await
    }
    /// Returns only newly added keys. Existing keys keep their labels.
    pub async fn import_github_ssh_keys(&self, fingerprints: Vec<String>) -> Result<Vec<SshKey>> {
        let selected = ImportGitHubSshKeys { fingerprints };
        self.json(Method::POST, "/ssh-keys/github", &[], Some(&selected))
            .await
    }
    pub async fn add_ssh_key(&self, label: String, public_key: String) -> Result<SshKey> {
        let key = NewSshKey { label, public_key };
        self.json(Method::POST, "/ssh-keys", &[], Some(&key)).await
    }
    pub async fn remove_ssh_key(&self, id: i64) -> Result<()> {
        self.delete(&format!("/ssh-keys/{id}")).await
    }
    pub async fn cli_login(&self, token: &str) -> Result<CliLogin> {
        self.get(&login_path(token)?).await
    }
    pub async fn approve_cli_login(&self, token: &str) -> Result<()> {
        self.post(&format!("{}/approve", login_path(token)?)).await
    }
    pub async fn start_login(&self, machine: String) -> Result<StartedCliLogin> {
        self.json(
            Method::POST,
            "/cli-logins",
            &[],
            Some(&NewCliLogin { machine }),
        )
        .await
    }
    /// The key, once the login is approved. It's given once: if that answer
    /// is lost, the next is that the login is gone.
    pub async fn collect_login(&self, collect_token: String) -> Result<CreatedApiKey> {
        let body = CollectCliLogin { collect_token };
        loop {
            if let Some(key) = outlasting(|| {
                self.json_idempotent(Method::POST, "/cli-logins/key", &[], Some(&body))
            })
            .await?
            {
                return Ok(key);
            }
        }
    }

    /// The newest sandboxes made before `before`, of every product or of one.
    pub async fn sandboxes(
        &self,
        before: Option<SandboxId>,
        product: Option<Product>,
    ) -> Result<SandboxesPage> {
        let mut query = optional("before", before);
        query.extend(optional("product", product));
        self.json(Method::GET, "/sandboxes", &query, None::<&()>)
            .await
    }
    pub async fn sandbox(&self, id: SandboxId) -> Result<Sandbox> {
        self.get(&format!("/sandboxes/{id}")).await
    }
    pub async fn check_form(&self, form: &SandboxForm) -> Result<FormCheck> {
        self.json(Method::POST, "/sandboxes/check", &[], Some(form))
            .await
    }
    /// Queue a run without waiting for a runner. Asked again if its answer is
    /// lost, it still makes one sandbox.
    pub async fn enqueue(&self, draft: &SandboxDraft) -> Result<Sandbox> {
        // An older controller would silently ignore the additional services.
        let route = if draft.compose.is_some() {
            "/sandboxes/compose"
        } else {
            "/sandboxes"
        };
        self.json_idempotent(Method::POST, route, &[request_key()?], Some(draft))
            .await
    }
    pub async fn branch_sandbox(&self, id: SandboxId, at: &BranchSandbox) -> Result<Sandbox> {
        self.json(
            Method::POST,
            &format!("/sandboxes/{id}/branch"),
            &[],
            Some(at),
        )
        .await
    }
    /// Not retried once it may have reached dvm.run: a lost answer can
    /// hide a batch it made.
    pub async fn branch_many(&self, id: SandboxId, request: &BranchMany) -> Result<BranchBatch> {
        self.json(
            Method::POST,
            &format!("/sandboxes/{id}/branches"),
            &[],
            Some(request),
        )
        .await
    }
    pub async fn sandbox_history(&self, id: SandboxId) -> Result<SandboxHistory> {
        self.get(&format!("/sandboxes/{id}/history")).await
    }
    /// The boots of the machine the recording `id` belongs to, and the
    /// newer release `id` can upgrade to, `upgrade_to`, when one is offered.
    pub async fn sandbox_boots(&self, id: SandboxId) -> Result<SandboxBoots> {
        self.get(&format!("/sandboxes/{id}/boots")).await
    }
    /// Reboots the running session `id`: the machine's next boot, from the
    /// files it saved, on the same release; it may still be queued. dvm.run takes
    /// one reboot of a recording at most, so a retry is safe: it answers
    /// with that boot or a conflict, never a second one.
    pub async fn reboot_sandbox(&self, id: SandboxId) -> Result<Sandbox> {
        self.json_idempotent(
            Method::POST,
            &format!("/sandboxes/{id}/reboot"),
            &[],
            None::<&()>,
        )
        .await
    }
    /// Reboots the running session `id` onto `release`, the newer release
    /// its boots offer as `upgrade_to`. Answers once dvm.run accepts, which
    /// can take a while as the runner fetches the release. The same request
    /// again answers with the same boot. Another release, or a reboot, is a
    /// conflict.
    pub async fn upgrade_sandbox(&self, id: SandboxId, release: &str) -> Result<Sandbox> {
        let upgrade = SandboxUpgrade {
            release: release.to_owned(),
        };
        self.json_idempotent(
            Method::POST,
            &format!("/sandboxes/{id}/upgrade"),
            &[],
            Some(&upgrade),
        )
        .await
    }
    /// The runs of GitHub Actions workflows with a job in a sandbox, newest first.
    pub async fn ci_runs(&self, before: Option<u64>) -> Result<CiRunsPage> {
        let before = before.map(|id| ("before", id.to_string()));
        self.json(Method::GET, "/ci/runs", before.as_slice(), None::<&()>)
            .await
    }
    /// The GitHub Actions job that the sandbox `id` ran, or that it's a branch of.
    pub async fn ci_job(&self, id: SandboxId) -> Result<CiJobRun> {
        self.get(&format!("/ci/jobs/{id}")).await
    }
    pub async fn delete_sandbox(&self, id: SandboxId) -> Result<()> {
        self.delete(&format!("/sandboxes/{id}")).await
    }
    pub async fn set_network(&self, id: SandboxId, network: &SandboxNetwork) -> Result<Sandbox> {
        self.json(
            Method::PUT,
            &format!("/sandboxes/{id}/network"),
            &[],
            Some(network),
        )
        .await
    }
    /// Whether the session `id` keeps running while none of its commands does.
    pub async fn set_keep_running(&self, id: SandboxId, keep_running: bool) -> Result<Sandbox> {
        self.json(
            Method::PUT,
            &format!("/sandboxes/{id}/keep-running"),
            &[],
            Some(&keep_running),
        )
        .await
    }
    /// Replaces its owner's evaluation of the ended sandbox `id`.
    pub async fn set_evaluation(&self, id: SandboxId, evaluation: &Evaluation) -> Result<Run> {
        self.json(
            Method::PUT,
            &format!("/sandboxes/{id}/evaluation"),
            &[],
            Some(evaluation),
        )
        .await
    }
    pub async fn act(&self, id: SandboxId, action: RunAction) -> Result<Run> {
        let path = format!("/sandboxes/{id}/{action}");
        if action == RunAction::Stop {
            self.json_idempotent(Method::POST, &path, &[], None::<&()>)
                .await
        } else {
            self.post(&path).await
        }
    }
    pub async fn stats(&self, id: SandboxId) -> Result<Vec<StatsSample>> {
        self.get(&format!("/sandboxes/{id}/stats")).await
    }
    pub async fn timeline(&self, id: SandboxId) -> Result<Option<SandboxTimeline>> {
        match self.get(&format!("/sandboxes/{id}/timeline")).await {
            Err(Error::NotFound { .. }) => Ok(None),
            result => result.map(Some),
        }
    }
    /// One page of the run's raw streams at independent byte offsets.
    /// For command sessions, stdout contains framed replies for all commands.
    pub async fn sandbox_output_after(
        &self,
        id: SandboxId,
        offset: u64,
        stderr_offset: u64,
    ) -> Result<OutputAfter> {
        self.output_after(&format!("/sandboxes/{id}/output"), offset, stderr_offset)
            .await
    }
    /// A snapshot of all calls in input order, including those still running.
    pub async fn sandbox_calls(&self, id: SandboxId) -> Result<Vec<SandboxCall>> {
        self.get(&format!("/sandboxes/{id}/calls")).await
    }
    /// The calls that changed of up to [`CallsSeen::MOST`] sandboxes, once any
    /// did; none if none does for a while. What doesn't fit in an answer comes
    /// with the next. A sandbox that can't be seen has none.
    pub async fn changed_calls(&self, seen: &[CallsSeen]) -> Result<Vec<ChangedCalls>> {
        self.json_idempotent(Method::POST, "/sandboxes/calls", &[], Some(&seen))
            .await
    }
    pub async fn call_output(&self, id: SandboxId, call: u64) -> Result<CallOutput> {
        self.get(&format!("/sandboxes/{id}/calls/{call}/output"))
            .await
    }
    /// Start an interactive seek. Watch events for the resulting held stop.
    pub async fn seek(
        &self,
        id: SandboxId,
        seek: &SeekSandbox,
        after: Option<u64>,
    ) -> Result<SandboxInspection> {
        self.json(
            Method::POST,
            &format!("/sandboxes/{id}/seek"),
            &optional("after_seek", after),
            Some(seek),
        )
        .await
    }
    pub async fn inspection(&self, id: SandboxId) -> Result<SandboxInspection> {
        self.get(&format!("/sandboxes/{id}/inspection")).await
    }
    pub async fn prepare_inspection(&self, id: SandboxId) -> Result<()> {
        self.post(&format!("/sandboxes/{id}/inspection/prepare"))
            .await
    }
    pub async fn inspection_stops(&self, id: SandboxId) -> Result<Vec<InspectionStop>> {
        self.get(&format!("/sandboxes/{id}/inspection/stops")).await
    }
    pub async fn inspection_stats(&self, id: SandboxId) -> Result<Vec<StatsSample>> {
        self.get(&format!("/sandboxes/{id}/inspection/stats")).await
    }
    pub async fn inspection_events(&self, id: SandboxId) -> Result<WatchedEvents> {
        self.get(&format!("/sandboxes/{id}/inspection/events"))
            .await
    }
    pub async fn step_inspection(
        &self,
        id: SandboxId,
        step: &StepSandbox,
    ) -> Result<SandboxInspection> {
        self.json(
            Method::POST,
            &format!("/sandboxes/{id}/inspection/step"),
            &[],
            Some(step),
        )
        .await
    }
    pub async fn continue_inspection(
        &self,
        id: SandboxId,
        resume: &ContinueSandbox,
    ) -> Result<SandboxInspection> {
        self.json(
            Method::POST,
            &format!("/sandboxes/{id}/inspection/continue"),
            &[],
            Some(resume),
        )
        .await
    }
    pub async fn pause_inspection(&self, id: SandboxId) -> Result<SandboxInspection> {
        self.post(&format!("/sandboxes/{id}/inspection/pause"))
            .await
    }
    pub async fn stop_stack(&self, id: SandboxId, stop: u64) -> Result<StoppedStack> {
        self.get(&format!("/sandboxes/{id}/inspection/stops/{stop}/stack"))
            .await
    }
    pub async fn file_status(
        &self,
        id: SandboxId,
        stop: Option<u64>,
        file: FileNumber,
    ) -> Result<FileStatus> {
        self.get(&file_path(id, stop, file)).await
    }
    pub async fn file_entries(
        &self,
        id: SandboxId,
        stop: Option<u64>,
        file: FileNumber,
        from: u64,
    ) -> Result<DirectoryPage> {
        self.get(&format!(
            "{}/entries?from={from}",
            file_path(id, stop, file)
        ))
        .await
    }
    pub async fn file_bytes(
        &self,
        id: SandboxId,
        stop: Option<u64>,
        file: FileNumber,
        offset: u64,
        length: u32,
    ) -> Result<FileBytes> {
        self.get(&format!(
            "{}/bytes?offset={offset}&length={length}",
            file_path(id, stop, file)
        ))
        .await
    }
    pub async fn file_contents(
        &self,
        id: SandboxId,
        stop: Option<u64>,
        file: FileNumber,
    ) -> Result<Vec<u8>> {
        self.get_bytes(&format!("{}/download", file_path(id, stop, file)), &[])
            .await
    }
    pub fn file_download_url(
        &self,
        id: SandboxId,
        stop: Option<u64>,
        file: FileNumber,
        name: Option<FileName>,
    ) -> String {
        let query = name
            .map(|n| format!("?name={}", String::from(n)))
            .unwrap_or_default();
        format!(
            "{}/api{}/download{query}",
            self.api_url(),
            file_path(id, stop, file)
        )
    }
    pub async fn ask_file_changes(
        &self,
        id: SandboxId,
        request: &FileChangesRequest,
    ) -> Result<FileChangesExport> {
        self.json(
            Method::POST,
            &format!("/sandboxes/{id}/file-changes"),
            &[],
            Some(request),
        )
        .await
    }
    pub async fn file_changes_after(
        &self,
        id: SandboxId,
        export: RunId,
        length: u64,
    ) -> Result<FileChangesExport> {
        self.get(&format!(
            "/sandboxes/{id}/file-changes/{export}?length={length}"
        ))
        .await
    }
    pub fn file_changes_download_url(&self, id: SandboxId, export: RunId) -> String {
        format!(
            "{}/api/sandboxes/{id}/file-changes/{export}/download",
            self.api_url()
        )
    }
    pub async fn download_changes(&self, id: SandboxId, export: RunId) -> Result<Vec<u8>> {
        self.get_bytes(
            &format!("/sandboxes/{id}/file-changes/{export}/download"),
            &[],
        )
        .await
    }
    pub async fn make_film(&self, id: SandboxId) -> Result<SandboxFilm> {
        self.post(&format!("/sandboxes/{id}/film")).await
    }
    pub async fn film(&self, id: SandboxId, offset: Option<u64>) -> Result<Frame<FilmPart>> {
        self.film_frame(id, &optional("offset", offset)).await
    }
    /// What `film(id, None)` says of the film, without its bytes: a
    /// controller that predates the ask answers as `film(id, None)` does.
    pub async fn film_header(&self, id: SandboxId) -> Result<Frame<FilmPart>> {
        self.film_frame(id, &[("header", "true".to_owned())]).await
    }
    async fn film_frame(&self, id: SandboxId, query: Query<'_>) -> Result<Frame<FilmPart>> {
        frame(
            &self
                .get_bytes(&format!("/sandboxes/{id}/film"), query)
                .await?,
        )
    }
    pub async fn stop_screen(&self, id: SandboxId, stop: u64) -> Result<Option<Frame<ScreenSize>>> {
        let bytes = self
            .get_bytes(
                &format!("/sandboxes/{id}/inspection/stops/{stop}/screen"),
                &[],
            )
            .await?;
        if bytes.is_empty() {
            Ok(None)
        } else {
            frame(&bytes).map(Some)
        }
    }
    pub async fn live_screen(
        &self,
        id: SandboxId,
        after: Option<u64>,
    ) -> Result<Frame<LiveScreenPart>> {
        frame(
            &self
                .get_bytes(
                    &format!("/sandboxes/{id}/screen/live"),
                    &optional("after", after),
                )
                .await?,
        )
    }
}
