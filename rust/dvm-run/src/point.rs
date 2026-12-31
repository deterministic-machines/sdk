use crate::{Error, Result, calls::SandboxCalls, client::outlasting};
use dvm_api::{
    DvmStop, FileChangesExport, FileChangesState, FileStatus, InspectionWatches,
    PathDirectoryEntry, SeekSandbox, SeekTarget, StepPoint, WatchPoint, WatchPoints,
};
use reqwest::Method;

impl SandboxCalls {
    pub(crate) async fn seek(
        &self,
        target: SeekTarget,
        watches: Vec<WatchPoint>,
    ) -> Result<DvmStop> {
        let body = SeekSandbox {
            target,
            watches: encode_watches(watches)?,
        };
        self.client
            .json_idempotent(
                Method::POST,
                &format!("{}/points/seek", self.path),
                &[],
                Some(&body),
            )
            .await
    }

    pub(crate) async fn step(
        &self,
        stop: &DvmStop,
        watches: Vec<WatchPoint>,
    ) -> Result<Option<DvmStop>> {
        let body = StepPoint {
            thread: stop.thread,
            event: stop.event,
            watches: encode_watches(watches)?,
        };
        self.client
            .json_idempotent(
                Method::POST,
                &format!("{}/points/step", self.path),
                &[],
                Some(&body),
            )
            .await
    }

    pub(crate) async fn stat(
        &self,
        stop: &DvmStop,
        path: String,
        follow: bool,
    ) -> Result<FileStatus> {
        let mut query = fs_query(stop, path);
        query.push(("follow_symlinks", follow.to_string()));
        self.client
            .json(
                Method::GET,
                &format!("{}/fs/stat", self.path),
                &query,
                None::<&()>,
            )
            .await
    }

    pub(crate) async fn list_dir(
        &self,
        stop: &DvmStop,
        path: &str,
    ) -> Result<Vec<PathDirectoryEntry>> {
        self.client
            .json(
                Method::GET,
                &format!("{}/fs/list", self.path),
                &fs_query(stop, path.to_owned()),
                None::<&()>,
            )
            .await
    }

    pub(crate) async fn read_file(&self, stop: &DvmStop, path: &str) -> Result<Vec<u8>> {
        self.client
            .get_bytes(
                &format!("{}/fs/read", self.path),
                &fs_query(stop, path.to_owned()),
            )
            .await
    }

    pub(crate) async fn file_changes(&self, stop: &DvmStop, path: &str) -> Result<Vec<u8>> {
        let mut made: FileChangesExport = self
            .client
            .json_idempotent(
                Method::POST,
                &format!("{}/fs/changes", self.path),
                &fs_query(stop, path.to_owned()),
                None::<&()>,
            )
            .await?;
        while made.state.grows() {
            made = outlasting(|| {
                self.client
                    .file_changes_after(self.id, made.id, made.length)
            })
            .await?;
        }
        if let FileChangesState::Failed { reason } = made.state {
            return Err(Error::FileChangesFailed {
                path: path.to_owned(),
                reason,
            });
        }
        self.client.download_changes(self.id, made.id).await
    }
}

fn fs_query(stop: &DvmStop, path: String) -> Vec<(&'static str, String)> {
    vec![
        ("thread", stop.thread.to_string()),
        ("event", stop.event.to_string()),
        ("path", path),
    ]
}

fn encode_watches(watches: Vec<WatchPoint>) -> Result<InspectionWatches> {
    if watches.is_empty() {
        Ok(InspectionWatches::default())
    } else {
        WatchPoints::try_from(watches)
            .map(InspectionWatches::from)
            .map_err(|reason| Error::InvalidRequest { reason })
    }
}
