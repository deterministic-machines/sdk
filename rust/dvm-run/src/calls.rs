use crate::client::outlasting;
use crate::{Controller, Error, Result};
use dvm_api::{Run, RunAction, RunState, SandboxId};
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
            if let RunState::Exited { code } = run.state {
                return Ok(code);
            }
            run = self.newer_than(run).await?.run;
        }
    }

    pub(crate) async fn state(&self) -> Result<RunState> {
        Ok(self.sandbox().await?.run.state)
    }

    /// Ends it, as `docker kill` does, and waits until it has ended. One
    /// that already ended stays as it is.
    pub(crate) async fn stop(&self) -> Result<()> {
        match outlasting(|| self.client.act(self.id, RunAction::Stop)).await {
            Ok(_) => {}
            Err(refused @ Error::Conflict { .. }) => {
                if self.state().await?.is_active() {
                    return Err(refused);
                }
            }
            Err(error) => return Err(error),
        };
        Ok(())
    }

    /// Pauses it, through an outage of up to a minute.
    pub(crate) async fn pause(&self) -> Result<()> {
        self.bring_to(RunState::Paused, RunAction::Pause).await
    }

    /// Has it go on, as [`Self::pause`] pauses it.
    pub(crate) async fn resume(&self) -> Result<()> {
        self.bring_to(RunState::Running, RunAction::Resume).await
    }

    /// Brings it to `state` by `action`. If an attempt's answer was lost, that
    /// the next one is refused as it's there already means that it was done.
    async fn bring_to(&self, state: RunState, action: RunAction) -> Result<()> {
        let path = format!("{}/{action}", self.path);
        self.while_live(async {
            let mut unanswered = false;
            let answer = self
                .client
                .repeated(&path, &[], None, &mut unanswered)
                .await;
            match answer {
                Err(Error::Conflict { .. }) if unanswered && self.state().await? == state => Ok(()),
                answer => answer.map(drop),
            }
        })
        .await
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
        outlasting(|| self.client.sandbox(self.id)).await
    }

    /// Once its process runs, and a branch's past the switch to live, which
    /// it refuses input until.
    pub(crate) async fn wait_until_live(
        &self,
        mut sandbox: dvm_api::Sandbox,
    ) -> Result<dvm_api::Sandbox> {
        while !sandbox.is_live() {
            sandbox = self.newer_than(sandbox.run).await?;
        }
        Ok(sandbox)
    }

    async fn newer_than(&self, run: Run) -> Result<dvm_api::Sandbox> {
        let version = run
            .active_version()
            .map_err(|state| Error::ended(self.id, state))?;
        let query = [("newer_than", version.to_string())];
        let ask = || {
            self.client
                .json(Method::GET, &self.path, &query, None::<&()>)
        };
        outlasting(ask).await
    }
}
