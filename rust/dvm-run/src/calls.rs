use crate::{Controller, Error, Result};
use dvm_api::{Run, RunState, SandboxId};
use reqwest::Method;
use std::sync::Arc;
/// A sandbox's calls: its client,
/// its path, and what a refusal means once it ended.
#[derive(Clone, Debug)]
pub(crate) struct SandboxCalls {
    pub(crate) client: Arc<Controller>,
    pub(crate) id: SandboxId,
    pub(crate) path: String,
}

impl SandboxCalls {
    pub(crate) fn new(client: Arc<Controller>, id: SandboxId) -> Self {
        Self {
            path: format!("/sandboxes/{id}"),
            client,
            id,
        }
    }

    pub(crate) async fn wait(&self) -> Result<i32> {
        let mut run = self.sandbox().await?.run;
        loop {
            match run.state {
                RunState::Exited { code } => return Ok(code),
                state if !state.is_active() => return Err(Error::ended(self.id, state)),
                _ => run = self.newer_than(&run).await?.run,
            }
        }
    }

    pub(crate) async fn state(&self) -> Result<RunState> {
        Ok(self.sandbox().await?.run.state)
    }

    /// What `call` answers; if it's refused because the sandbox ended, that
    /// it ended, and how.
    pub(crate) async fn while_live<T>(&self, call: impl Future<Output = Result<T>>) -> Result<T> {
        match call.await {
            Err(refused @ Error::Conflict { .. }) => {
                Err(self.ended_error().await?.unwrap_or(refused))
            }
            answer => answer,
        }
    }

    /// What a call to it returns if it ended; `None` if it hasn't.
    pub(crate) async fn ended_error(&self) -> Result<Option<Error>> {
        let state = self.state().await?;
        Ok((!state.is_active()).then(|| Error::ended(self.id, state)))
    }

    pub(crate) async fn sandbox(&self) -> Result<dvm_api::Sandbox> {
        self.client.sandbox(self.id).await
    }

    /// Once its process runs, and a branch's past the switch to live, which
    /// it refuses input until.
    pub(crate) async fn wait_until_live(
        &self,
        mut sandbox: dvm_api::Sandbox,
    ) -> Result<dvm_api::Sandbox> {
        loop {
            if sandbox.is_live() {
                return Ok(sandbox);
            }
            let run = sandbox.run;
            if !run.state.is_active() {
                return Err(Error::ended(self.id, run.state));
            }
            sandbox = self.newer_than(&run).await?;
        }
    }

    async fn newer_than(&self, run: &Run) -> Result<dvm_api::Sandbox> {
        let query = [("newer_than", run.version.to_string())];
        self.client
            .json(Method::GET, &self.path, &query, None::<&()>)
            .await
    }
}
