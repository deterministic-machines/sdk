use dvm_api::{Build, BuildId, BuildLogPart, BuildsPage, Frame, NewBuild};
#[cfg(not(target_arch = "wasm32"))]
use futures_util::{StreamExt, TryStreamExt, stream::BoxStream};
use reqwest::Method;
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::Mutex;

#[cfg(not(target_arch = "wasm32"))]
use crate::client::outlasting;
use crate::client::request_key;
use crate::{Controller, Error, Result};

impl Controller {
    /// Queues a build. `source` is the gzipped tar a local installable is
    /// of, and otherwise empty. Asked again if its answer is lost, it still
    /// makes one build.
    pub async fn create_build(&self, build: &NewBuild, source: Vec<u8>) -> Result<Build> {
        let build =
            serde_json::to_string(build).map_err(|error| Error::Unexpected(error.to_string()))?;
        self.upload("/builds", &[("build", build), request_key()?], source)
            .await
    }

    pub async fn builds(&self, before: Option<BuildId>) -> Result<BuildsPage> {
        let before = before.map(|id| ("before", id.to_string()));
        self.json(Method::GET, "/builds", before.as_slice(), None::<&()>)
            .await
    }

    /// The build, at once, or, given the version last seen, once it has a
    /// newer one or a while has passed.
    pub async fn build(&self, id: BuildId, newer_than: Option<u64>) -> Result<Build> {
        let newer_than = newer_than.map(|version| ("newer_than", version.to_string()));
        let path = format!("/builds/{id}");
        self.json(Method::GET, &path, newer_than.as_slice(), None::<&()>)
            .await
    }

    /// The log's bytes past `offset`. While the build goes on, an answer
    /// waits a while for some.
    pub async fn build_log(&self, id: BuildId, offset: u64) -> Result<Frame<BuildLogPart>> {
        let query = [("offset", offset.to_string())];
        let bytes = self.get_bytes(&format!("/builds/{id}/log"), &query).await?;
        super::frame(&bytes)
    }

    pub async fn stop_build(&self, id: BuildId) -> Result<Build> {
        let path = format!("/builds/{id}/stop");
        self.json_idempotent(Method::POST, &path, &[], None::<&()>)
            .await
    }

    /// Deletes the build, its artifact and its recordings.
    pub async fn delete_build(&self, id: BuildId) -> Result<()> {
        self.delete(&format!("/builds/{id}")).await
    }

    pub fn build_artifact_url(&self, id: BuildId) -> String {
        format!("{}/api/builds/{id}/artifact", self.api_url())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn download_build(&self, id: BuildId) -> ArtifactDownload<'_> {
        ArtifactDownload {
            controller: self,
            path: format!("/builds/{id}/artifact"),
            arriving: None,
            taken: 0,
        }
    }
}

/// A succeeded build's artifact, as it arrives, through an outage of up to a
/// minute.
#[cfg(not(target_arch = "wasm32"))]
pub struct ArtifactDownload<'a> {
    controller: &'a Controller,
    path: String,
    arriving: Option<Arriving>,
    /// How many bytes [`Self::chunk`] has given.
    taken: usize,
}

/// One answer's bytes, the first `known` of which an earlier one brought.
#[cfg(not(target_arch = "wasm32"))]
struct Arriving {
    bytes: BoxStream<'static, Result<Vec<u8>>>,
    known: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl ArtifactDownload<'_> {
    /// The next bytes, or `None` at the end.
    pub async fn chunk(&mut self) -> Result<Option<Vec<u8>>> {
        let download = Mutex::new(self);
        outlasting(|| async { download.lock().await.next().await }).await
    }

    async fn next(&mut self) -> Result<Option<Vec<u8>>> {
        let arriving = match &mut self.arriving {
            Some(arriving) => arriving,
            none => none.insert(Arriving {
                bytes: self.controller.download(&self.path).await?.boxed(),
                known: self.taken,
            }),
        };
        loop {
            let mut bytes = match arriving.bytes.try_next().await {
                Ok(Some(bytes)) => bytes,
                Ok(None) => return Ok(None),
                Err(error) => {
                    self.arriving = None;
                    return Err(error);
                }
            };
            let known = arriving.known.min(bytes.len());
            arriving.known -= known;
            if known < bytes.len() {
                bytes.drain(..known);
                self.taken += bytes.len();
                return Ok(Some(bytes));
            }
        }
    }
}
