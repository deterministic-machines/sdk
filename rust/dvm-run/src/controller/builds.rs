use dvm_api::{Build, BuildId, BuildLogPart, BuildsPage, Frame, NewBuild, decode_frame};
#[cfg(not(target_arch = "wasm32"))]
use futures_util::{StreamExt, TryStreamExt, stream::BoxStream};
use reqwest::Method;

use crate::{Controller, Error, Result};

impl Controller {
    /// Queues a build. `source` is the gzipped tar a local installable is
    /// of, and otherwise empty. Not retried once it may have reached
    /// dvm.run: a lost answer can hide a build it made.
    pub async fn create_build(&self, build: &NewBuild, source: Vec<u8>) -> Result<Build> {
        let build =
            serde_json::to_string(build).map_err(|error| Error::Unexpected(error.to_string()))?;
        self.upload("/builds", &[("build", build)], source).await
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
        decode_frame(&bytes).map_err(|error| Error::Unexpected(error.to_string()))
    }

    pub async fn stop_build(&self, id: BuildId) -> Result<Build> {
        let path = format!("/builds/{id}/stop");
        self.json_idempotent(Method::POST, &path, &[], None::<&()>)
            .await
    }

    /// Deletes the build, its artifact and its recordings.
    pub async fn delete_build(&self, id: BuildId) -> Result<()> {
        self.json(Method::DELETE, &format!("/builds/{id}"), &[], None::<&()>)
            .await
    }

    pub fn build_artifact_url(&self, id: BuildId) -> String {
        format!("{}/api/builds/{id}/artifact", self.api_url())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_build(&self, id: BuildId) -> Result<ArtifactDownload> {
        let path = format!("/builds/{id}/artifact");
        let bytes = self.download(&path).await?;
        Ok(ArtifactDownload(bytes.boxed()))
    }
}

/// A succeeded build's artifact, as it arrives.
#[cfg(not(target_arch = "wasm32"))]
pub struct ArtifactDownload(BoxStream<'static, Result<Vec<u8>>>);

#[cfg(not(target_arch = "wasm32"))]
impl ArtifactDownload {
    /// The next bytes, or `None` at the end.
    pub async fn chunk(&mut self) -> Result<Option<Vec<u8>>> {
        self.0.try_next().await
    }
}
