use crate::calls::SandboxCalls;
use crate::runtime::Task;
use std::future::IntoFuture;
use std::sync::{Arc, Mutex};

use dvm_api::{
    BranchSandbox, BranchedFrom, EnvironmentVariable, RunAction, RunOutput, RunState, SandboxDraft,
    SandboxId, SandboxNetwork, SandboxSpec, SeekTarget,
};

use crate::command::{CommandLine, RunBuilder, StartBuilder, WriteFileBuilder, no_commands};
use crate::error::{Error, Result};
use crate::sandbox_session::Session;
use crate::{Client, Controller};
use dvm_api::{DvmStop, FileStatus, PathDirectoryEntry, StopEvent, WatchPoint};
use std::collections::HashMap;

/// A sandbox, from [`Client::create_sandbox`] or [`Client::connect_sandbox`].
/// With neither command nor entrypoint it takes commands. Otherwise it is
/// one run of the supplied program. Dropping it does not end or stop it.
#[derive(Clone, Debug)]
pub struct Sandbox {
    calls: SandboxCalls,
    spec: Arc<Mutex<SandboxSpec>>,
    branched_from: Option<BranchedFrom>,
    session: Option<Session>,
}

/// What a sandbox is made of: [`Client::create_sandbox`], then what differs
/// from 1 vCPU, 1024 MiB, seed 0, the image's variables, and a name after
/// the image; awaited, the sandbox, once it's running.
#[must_use = "a sandbox is made once this is awaited"]
pub struct SandboxBuilder {
    client: Arc<Controller>,
    draft: SandboxDraft,
}

impl Client {
    /// A sandbox of `image`, as `docker run` takes it, once it's running.
    pub fn create_sandbox(&self, image: impl Into<String>) -> SandboxBuilder {
        self.create_from_draft(SandboxDraft {
            image: image.into(),
            ..SandboxDraft::default()
        })
    }

    pub fn create_from_draft(&self, draft: SandboxDraft) -> SandboxBuilder {
        SandboxBuilder {
            client: self.controller(),
            draft,
        }
    }

    /// A handle to a sandbox made elsewhere.
    pub async fn connect_sandbox(&self, id: SandboxId) -> Result<Sandbox> {
        let sandbox = self.sandbox(id).await?;
        Ok(Sandbox::new(
            SandboxCalls::new(self.controller(), id),
            sandbox,
            None,
        ))
    }
}
impl SandboxBuilder {
    /// Run the project's original service programs alongside command servers.
    pub fn compose(mut self, project: dvm_api::SandboxCompose) -> Self {
        self.draft.compose = Some(Box::new(project));
        self
    }

    pub fn command(mut self, command: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.draft.command = command.into_iter().map(Into::into).collect();
        self
    }

    pub fn entrypoint(mut self, entrypoint: impl Into<String>) -> Self {
        self.draft.entrypoint = Some(entrypoint.into());
        self
    }

    pub fn cpus(mut self, cpus: u32) -> Self {
        self.draft.cpus = cpus;
        self
    }

    pub fn memory_mib(mut self, memory_mib: u32) -> Self {
        self.draft.memory_mib = memory_mib;
        self
    }

    /// The seed of everything random in it, so a run is the same each time.
    pub fn seed(mut self, seed: u64) -> Self {
        self.draft.seed = seed;
        self
    }

    /// Where its connections out may go: [`SandboxNetwork::Public`] unless given.
    pub fn network(mut self, network: SandboxNetwork) -> Self {
        self.draft.network = network;
        self
    }

    /// A variable for its processes, beside the image's.
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let (name, value) = (name.into(), value.into());
        self.draft
            .environment
            .push(EnvironmentVariable { name, value });
        self
    }

    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.draft.name = name.into();
        self
    }

    async fn create(self) -> Result<Sandbox> {
        let created = self.client.enqueue(&self.draft).await?;
        Sandbox::started(self.client, created, Some(0)).await
    }
}

impl IntoFuture for SandboxBuilder {
    type Output = Result<Sandbox>;
    type IntoFuture = Task<Result<Sandbox>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.create())
    }
}

/// Commands and files in one service. All handles share the sandbox's ordered input.
#[derive(Clone, Debug)]
pub struct Service {
    session: Session,
}

impl Service {
    pub fn run(&self, command: impl Into<CommandLine>) -> RunBuilder {
        RunBuilder(self.start(command))
    }

    pub fn start(&self, command: impl Into<CommandLine>) -> StartBuilder {
        StartBuilder::for_command(Some(self.session.clone()), command.into())
    }

    pub fn start_request(&self, run: dvm_api::SandboxRun, stdin: Option<Vec<u8>>) -> StartBuilder {
        StartBuilder::new(Some(self.session.clone()), run, stdin)
    }

    pub fn write_file(&self, path: impl Into<String>, data: impl AsRef<[u8]>) -> WriteFileBuilder {
        self.write_bytes(path.into(), data.as_ref().to_vec())
    }

    pub fn write_bytes(&self, path: String, data: Vec<u8>) -> WriteFileBuilder {
        WriteFileBuilder::new(Some(self.session.clone()), path, data)
    }

    pub async fn read_file(&self, path: impl Into<String>) -> Result<Vec<u8>> {
        self.session.read_file(path.into()).await
    }

    /// Send SIGKILL to this service's init and wait for the namespace to drain.
    pub async fn stop(&self) -> Result<()> {
        self.session.stop_service().await
    }
}

impl Sandbox {
    fn new(calls: SandboxCalls, sandbox: dvm_api::Sandbox, input_offset: Option<u64>) -> Self {
        let dvm_api::Sandbox {
            spec,
            branched_from,
            ..
        } = sandbox;
        let session = spec.takes_commands().then(|| {
            let session = Session::new(calls.clone(), input_offset);
            match spec.command_service(None) {
                Some((name, service)) => session.targeting(name, service),
                None => session,
            }
        });
        Self {
            calls,
            spec: Arc::new(Mutex::new(spec)),
            branched_from,
            session,
        }
    }

    async fn branch_from(parent: &SandboxCalls, thread: u64, event: u64) -> Result<Self> {
        let created = parent
            .client
            .branch_sandbox(parent.id, &BranchSandbox { thread, event })
            .await?;
        Self::started(parent.client.clone(), created, None).await
    }

    async fn started(
        client: Arc<Controller>,
        created: dvm_api::Sandbox,
        input_offset: Option<u64>,
    ) -> Result<Self> {
        let calls = SandboxCalls::new(client, created.id);
        // Dropped while it starts, it's stopped: no one holds it.
        let mut stop_on_drop = StopOnDrop(Some(calls.clone()));
        let live = calls.wait_until_live(created).await?;
        stop_on_drop.0 = None;
        Ok(Self::new(calls, live, input_offset))
    }

    pub fn id(&self) -> SandboxId {
        self.calls.id
    }

    pub fn name(&self) -> String {
        self.spec.lock().unwrap().name().to_owned()
    }

    pub fn spec(&self) -> SandboxSpec {
        self.spec.lock().unwrap().clone()
    }

    /// Where it was branched from, if it was: [`Sandbox::branch`].
    pub fn branched_from(&self) -> Option<BranchedFrom> {
        self.branched_from
    }

    /// A new sandbox, once it runs live, that replays this ended one to the
    /// first quiet moment at or after `thread`'s `event`, then runs live,
    /// recorded, with the same spec. Its [`Sandbox::branched_from`] says
    /// where the switch landed.
    pub async fn branch(&self, thread: u64, event: u64) -> Result<Sandbox> {
        Self::branch_from(&self.calls, thread, event).await
    }

    /// Where it is: queued, running, paused, exited, stopped, failed.
    pub async fn state(&self) -> Result<RunState> {
        self.calls.state().await
    }

    pub async fn pause(&self) -> Result<()> {
        self.act(RunAction::Pause).await
    }

    pub async fn resume(&self) -> Result<()> {
        self.act(RunAction::Resume).await
    }

    /// Where its connections out may go from now on; those open stay.
    pub async fn set_network(&self, network: &SandboxNetwork) -> Result<()> {
        let calls = &self.calls;
        let updated = calls
            .while_live(calls.client.set_network(calls.id, network))
            .await?;
        *self.spec.lock().unwrap() = updated.spec;
        Ok(())
    }

    /// Ends it, as `docker kill` does, and waits until it has ended. Its
    /// recording stays whole: it can be sought and inspected like an exited
    /// one. One that already ended stays as it is.
    pub async fn stop(&self) -> Result<()> {
        let calls = &self.calls;
        match calls.client.act(calls.id, RunAction::Stop).await {
            Ok(_) => {}
            Err(refused @ Error::Conflict { .. }) => {
                if calls.state().await?.is_active() {
                    return Err(refused);
                }
            }
            Err(error) => return Err(error),
        };
        Ok(())
    }

    /// The program's exit code; stopped and failed runs return their error.
    pub async fn wait(&self) -> Result<i32> {
        self.calls.wait().await
    }

    /// Target one service in a Compose sandbox.
    pub fn service(&self, name: &str) -> Result<Service> {
        let spec = self.spec.lock().unwrap();
        let (name, service) =
            spec.command_service(Some(name))
                .ok_or_else(|| Error::SandboxRequest {
                    reason: format!("unknown service {name:?}"),
                })?;
        let session = self.session.as_ref().ok_or_else(no_commands)?;
        Ok(Service {
            session: session.targeting(name, service),
        })
    }

    /// Kill a service and wait for its processes to release their files.
    pub async fn stop_service(&self, name: &str) -> Result<()> {
        self.service(name)?.stop().await
    }

    /// Runs argv or a script, with stdin sent then closed, to its end.
    pub fn run(&self, command: impl Into<CommandLine>) -> RunBuilder {
        RunBuilder(self.start(command))
    }

    /// Returns once started. Omitted stdin stays open for the handle.
    pub fn start(&self, command: impl Into<CommandLine>) -> StartBuilder {
        StartBuilder::for_command(self.session.clone(), command.into())
    }

    pub fn start_request(&self, run: dvm_api::SandboxRun, stdin: Option<Vec<u8>>) -> StartBuilder {
        StartBuilder::new(self.session.clone(), run, stdin)
    }

    /// Writes in pieces. Parent directories must exist. A failed write can
    /// leave a partial file, with no protocol operation to roll it back.
    pub fn write_file(&self, path: impl Into<String>, data: impl AsRef<[u8]>) -> WriteFileBuilder {
        self.write_bytes(path.into(), data.as_ref().to_vec())
    }

    pub fn write_bytes(&self, path: String, data: Vec<u8>) -> WriteFileBuilder {
        WriteFileBuilder::new(self.session.clone(), path, data)
    }

    pub async fn read_file(&self, path: impl Into<String>) -> Result<Vec<u8>> {
        self.session
            .as_ref()
            .ok_or_else(no_commands)?
            .read_file(path.into())
            .await
    }

    /// Raw process output. A command sandbox's stdout is server answer frames.
    pub async fn output(&self) -> Result<RunOutput> {
        let path = format!("{}/output", self.calls.path);
        self.calls.client.output(&path).await
    }

    pub fn seek(&self, target: SeekTarget) -> SeekBuilder {
        SeekBuilder {
            calls: self.calls.clone(),
            target,
            watches: Vec::new(),
        }
    }

    pub fn seek_end(&self) -> SeekBuilder {
        self.seek(SeekTarget::End)
    }

    pub fn seek_at_ns(&self, ns: u64) -> SeekBuilder {
        self.seek(SeekTarget::AtNs { ns })
    }

    pub fn seek_event(&self, thread: u64, event: u64) -> SeekBuilder {
        self.seek(SeekTarget::Event { thread, event })
    }

    /// Stops it at scope end, including cancellation, if it hasn't ended.
    pub async fn scope<T>(&self, operation: impl AsyncFnOnce(&Self) -> Result<T>) -> Result<T> {
        let mut cleanup = FinishScopeOnDrop(Some(self.clone()));
        let result = operation(self).await;
        let stopped = self.finish_scope().await;
        cleanup.0 = None;
        let value = result?;
        stopped?;
        Ok(value)
    }

    async fn finish_scope(&self) -> Result<()> {
        if self.state().await?.is_active() {
            self.stop().await?;
        }
        Ok(())
    }

    async fn act(&self, action: RunAction) -> Result<()> {
        let calls = &self.calls;
        calls
            .while_live(calls.client.act(calls.id, action))
            .await
            .map(drop)
    }
}

/// Stops the sandbox, if it's still held when dropped: a creation given up
/// on leaves nothing running.
struct StopOnDrop(Option<SandboxCalls>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let Some(calls) = self.0.take() else {
            return;
        };
        crate::runtime::spawn(Box::pin(async move {
            let _ = calls.client.act(calls.id, RunAction::Stop).await;
        }));
    }
}

struct FinishScopeOnDrop(Option<Sandbox>);
impl Drop for FinishScopeOnDrop {
    fn drop(&mut self) {
        if let Some(sandbox) = self.0.take() {
            crate::runtime::spawn(Box::pin(async move {
                let _ = sandbox.finish_scope().await;
            }));
        }
    }
}

#[derive(Clone, Debug)]
pub struct SandboxPoint {
    calls: SandboxCalls,
    stop: Arc<DvmStop>,
}

#[must_use = "a seek happens once awaited"]
pub struct SeekBuilder {
    calls: SandboxCalls,
    target: SeekTarget,
    watches: Vec<WatchPoint>,
}

#[must_use = "a step happens once awaited"]
pub struct StepBuilder {
    point: SandboxPoint,
    watches: Vec<WatchPoint>,
}

#[must_use = "stat runs once awaited"]
pub struct StatBuilder {
    point: SandboxPoint,
    path: String,
    follow_symlinks: bool,
}

impl SeekBuilder {
    pub fn watch(mut self, watch: WatchPoint) -> Self {
        self.watches.push(watch);
        self
    }

    pub fn watches(mut self, watches: impl IntoIterator<Item = WatchPoint>) -> Self {
        self.watches.extend(watches);
        self
    }

    async fn run(self) -> Result<SandboxPoint> {
        let stop = self.calls.seek(self.target, self.watches).await?;
        Ok(SandboxPoint {
            calls: self.calls,
            stop: Arc::new(stop),
        })
    }
}

impl IntoFuture for SeekBuilder {
    type Output = Result<SandboxPoint>;
    type IntoFuture = Task<Result<SandboxPoint>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

impl StepBuilder {
    pub fn watch(mut self, watch: WatchPoint) -> Self {
        self.watches.push(watch);
        self
    }

    pub fn watches(mut self, watches: impl IntoIterator<Item = WatchPoint>) -> Self {
        self.watches.extend(watches);
        self
    }

    async fn run(self) -> Result<Option<SandboxPoint>> {
        let next = self
            .point
            .calls
            .step(&self.point.stop, self.watches)
            .await?;
        Ok(next.map(|stop| SandboxPoint {
            calls: self.point.calls,
            stop: Arc::new(stop),
        }))
    }
}

impl IntoFuture for StepBuilder {
    type Output = Result<Option<SandboxPoint>>;
    type IntoFuture = Task<Result<Option<SandboxPoint>>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

impl StatBuilder {
    pub fn follow_symlinks(mut self, follow: bool) -> Self {
        self.follow_symlinks = follow;
        self
    }

    async fn run(self) -> Result<FileStatus> {
        self.point
            .calls
            .stat(&self.point.stop, self.path, self.follow_symlinks)
            .await
    }
}

impl IntoFuture for StatBuilder {
    type Output = Result<FileStatus>;
    type IntoFuture = Task<Result<FileStatus>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

impl SandboxPoint {
    pub fn sandbox_id(&self) -> SandboxId {
        self.calls.id
    }

    /// [`Sandbox::branch`] at this point.
    pub async fn branch(&self) -> Result<Sandbox> {
        Sandbox::branch_from(&self.calls, self.thread(), self.event()).await
    }

    pub fn ns(&self) -> Option<u64> {
        self.stop.recording_ns
    }

    pub fn thread(&self) -> u64 {
        self.stop.thread
    }

    pub fn process(&self) -> u64 {
        self.stop.process
    }

    pub fn operations(&self) -> u64 {
        self.stop.operations
    }

    pub fn event(&self) -> u64 {
        self.stop.event
    }

    pub fn at(&self) -> &StopEvent {
        &self.stop.at
    }

    pub fn stats(&self) -> &HashMap<String, u64> {
        &self.stop.stats
    }

    pub fn step(&self) -> StepBuilder {
        StepBuilder {
            point: self.clone(),
            watches: Vec::new(),
        }
    }

    pub fn snapshot(&self) -> (SandboxId, &DvmStop) {
        (self.calls.id, &self.stop)
    }

    pub fn stat(&self, path: impl Into<String>) -> StatBuilder {
        StatBuilder {
            point: self.clone(),
            path: path.into(),
            follow_symlinks: true,
        }
    }

    pub async fn list_dir(&self, path: impl AsRef<str>) -> Result<Vec<PathDirectoryEntry>> {
        self.calls.list_dir(&self.stop, path.as_ref()).await
    }

    pub async fn read_file(&self, path: impl AsRef<str>) -> Result<Vec<u8>> {
        self.calls.read_file(&self.stop, path.as_ref()).await
    }

    /// Every change to the regular file at `path` here, over the whole
    /// recording, as a Parquet file: a row a change, in the order they were
    /// made. dvm.run replays the recording to make it, once per file.
    pub async fn file_changes(&self, path: impl AsRef<str>) -> Result<Vec<u8>> {
        self.calls.file_changes(&self.stop, path.as_ref()).await
    }
}
