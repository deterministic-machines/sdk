//! dvm.run's REST API types and checked request drafts.

mod account;
mod build;
mod capacity;
mod ci;
mod compose;
mod file_changes;
mod form;
mod guest_files;
mod image_reference;
mod inspection;
mod playback;
mod protocol;
mod run;
mod sandbox;
mod timestamp;

pub use account::*;
pub use build::*;
pub use capacity::Capacity;
pub use ci::{CiJob, CiJobRun, CiRun, CiRunsPage, CiStep};
pub use compose::{
    ComposeCondition, ComposeDependency, ComposeHealthCheck, ComposeService, SandboxCompose,
};
pub use file_changes::{FileChangesExport, FileChangesRequest, FileChangesState};
pub use form::*;
pub use guest_files::{FileName, FileStatus, FileTime, FileType, PathDirectoryEntry};
pub use image_reference::{ImageReference, InvalidImageReference};
pub use inspection::{
    DecodedArgument, DecodedValue, DvmStop, InspectionWatches, SeekSandbox, SeekTarget, StepPoint,
    StopEvent, SyscallName, WatchPoint, WatchPoints,
};
pub use playback::*;
pub use protocol::*;
pub use run::{
    ByteChunk, Evaluation, InvalidRunAction, OutputStream, Run, RunAction, RunId, RunOutput,
    RunState, SandboxId,
};
pub use sandbox::SandboxNetwork;
pub use sandbox::{
    BranchBatch, BranchMany, BranchSandbox, BranchedFrom, EnvironmentVariable, HistoryNode,
    Product, Sandbox, SandboxBoot, SandboxBoots, SandboxDraft, SandboxHistory, SandboxSpec,
    SandboxUpgrade, SandboxesPage, SpecError, SpecField,
};
pub use timestamp::Timestamp;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ApiError {
    pub message: String,
}

#[cfg(feature = "typescript")]
pub fn export_typescript(config: &ts_rs::Config) -> Result<(), ts_rs::ExportError> {
    use ts_rs::TS;
    Account::export_all(config)?;
    Billing::export_all(config)?;
    BillingRedirect::export_all(config)?;
    CallOutcome::export_all(config)?;
    CallOutput::export_all(config)?;
    CallRequest::export_all(config)?;
    ContinueSandbox::export_all(config)?;
    ControllerEvent::export_all(config)?;
    CoreSpan::export_all(config)?;
    CoreTimeline::export_all(config)?;
    DirectoryEntry::export_all(config)?;
    DirectoryPage::export_all(config)?;
    ExecEvent::export_all(config)?;
    FileBytes::export_all(config)?;
    FileError::export_all(config)?;
    FilePages::export_all(config)?;
    Following::export_all(config)?;
    FileRefusal::export_all(config)?;
    FilmPart::export_all(config)?;
    FilmRecord::export_all(config)?;
    FilmState::export_all(config)?;
    FormCheck::export_all(config)?;
    FormField::export_all(config)?;
    HistoryNode::export_all(config)?;
    InputMark::export_all(config)?;
    InspectionSnapshot::export_all(config)?;
    InspectionSnapshots::export_all(config)?;
    InspectionStop::export_all(config)?;
    LaneActivity::export_all(config)?;
    LeftOutThreads::export_all(config)?;
    LiveScreenPart::export_all(config)?;
    LogPart::export_all(config)?;
    LogParts::export_all(config)?;
    NativeFrame::export_all(config)?;
    OutputMark::export_all(config)?;
    OutputSpan::export_all(config)?;
    Plan::export_all(config)?;
    PlanName::export_all(config)?;
    PythonFrame::export_all(config)?;
    QueueReason::export_all(config)?;
    RunStage::export_all(config)?;
    CallsSeen::export_all(config)?;
    ChangedCalls::export_all(config)?;
    SandboxCall::export_all(config)?;
    SandboxFilm::export_all(config)?;
    SandboxForm::export_all(config)?;
    SandboxHistory::export_all(config)?;
    SandboxInspection::export_all(config)?;
    SandboxScreen::export_all(config)?;
    SandboxTimeline::export_all(config)?;
    StackFrame::export_all(config)?;
    StackModule::export_all(config)?;
    StatsSample::export_all(config)?;
    StepSandbox::export_all(config)?;
    StopError::export_all(config)?;
    StopRefusal::export_all(config)?;
    StoppedStack::export_all(config)?;
    Subscription::export_all(config)?;
    SubscriptionStatus::export_all(config)?;
    ThreadEvent::export_all(config)?;
    ThreadEventKind::export_all(config)?;
    ThreadLane::export_all(config)?;
    ThreadOrigin::export_all(config)?;
    UserCredit::export_all(config)?;
    WaitlistDetails::export_all(config)?;
    Waitlisted::export_all(config)?;
    WatchedEvent::export_all(config)?;
    WatchedEvents::export_all(config)?;
    Build::export_all(config)?;
    BuildLogPart::export_all(config)?;
    BuildsPage::export_all(config)?;
    NewBuild::export_all(config)?;
    ApiError::export_all(config)?;
    ApiKey::export_all(config)?;
    BranchBatch::export_all(config)?;
    BranchMany::export_all(config)?;
    BranchSandbox::export_all(config)?;
    ByteChunk::export_all(config)?;
    Capacity::export_all(config)?;
    CiRunsPage::export_all(config)?;
    CiJobRun::export_all(config)?;
    CliLogin::export_all(config)?;
    CreatedApiKey::export_all(config)?;
    DecodedArgument::export_all(config)?;
    DecodedValue::export_all(config)?;
    DvmStop::export_all(config)?;
    EnvironmentVariable::export_all(config)?;
    Evaluation::export_all(config)?;
    FileChangesExport::export_all(config)?;
    FileChangesRequest::export_all(config)?;
    FileName::export_all(config)?;
    FileStatus::export_all(config)?;
    FileTime::export_all(config)?;
    FileType::export_all(config)?;
    GitHubSshKeys::export_all(config)?;
    ImageReference::export_all(config)?;
    ImportGitHubSshKeys::export_all(config)?;
    InspectionWatches::export_all(config)?;
    Me::export_all(config)?;
    NewApiKey::export_all(config)?;
    NewSshKey::export_all(config)?;
    OutputStream::export_all(config)?;
    PathDirectoryEntry::export_all(config)?;
    Product::export_all(config)?;
    Run::export_all(config)?;
    RunAction::export_all(config)?;
    RunId::export_all(config)?;
    RunOutput::export_all(config)?;
    RunState::export_all(config)?;
    Sandbox::export_all(config)?;
    SandboxAnswer::export_all(config)?;
    SandboxBoot::export_all(config)?;
    SandboxBoots::export_all(config)?;
    SandboxDraft::export_all(config)?;
    SandboxId::export_all(config)?;
    SandboxInput::export_all(config)?;
    SandboxInputState::export_all(config)?;
    SandboxNetwork::export_all(config)?;
    SandboxRequest::export_all(config)?;
    SandboxSpec::export_all(config)?;
    SandboxUpgrade::export_all(config)?;
    SandboxesPage::export_all(config)?;
    SeekSandbox::export_all(config)?;
    SeekTarget::export_all(config)?;
    SshAccess::export_all(config)?;
    SshEndpoint::export_all(config)?;
    SshKey::export_all(config)?;
    StopEvent::export_all(config)?;
    SyscallName::export_all(config)?;
    Timestamp::export_all(config)?;
    UserLimits::export_all(config)?;
    WatchPoint::export_all(config)?;
    WatchPoints::export_all(config)?;
    Ok(())
}

#[cfg(all(test, feature = "typescript"))]
mod typescript_tests {
    #[test]
    fn every_type_is_written_to_one_file() {
        let directory = std::env::temp_dir().join(format!("dvm-api-{}", std::process::id()));
        let config = ts_rs::Config::from_env().with_out_dir(&directory);
        super::export_typescript(&config).unwrap();
        let written = std::fs::read_to_string(directory.join("controller-api.ts")).unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        for declaration in [
            "export type Sandbox = ",
            "export type DvmStop = ",
            "export type FileStatus = ",
            "export type ApiError = ",
            "export type BranchMany = { at: BranchSandbox, count: number, };",
            "export type BranchBatch = { sandboxes: Array<SandboxId>, };",
            "export type SandboxHistory = { root: SandboxId, nodes: Array<HistoryNode>, };",
            "export type HistoryNode = { id: SandboxId, run: Run | null, branched_from: BranchedFrom | null, requested: BranchSandbox | null, length_us: number | null, };",
            "export type SandboxBoots = { machine: SandboxId, current: SandboxId, boots: Array<SandboxBoot>, can_reboot: boolean, upgrade_to?: string, };",
            "export type SandboxUpgrade = { release: string, };",
            "export type SandboxBoot = { sandbox: SandboxId, release: string | null, };",
            "export type Evaluation = { label: string, passed: boolean, detail?: string, };",
            "export type SshAccess = { endpoint: SshEndpoint | null, keys: Array<SshKey>, };",
            "export type Me = ",
            "export type SandboxRequest = ",
            "export type SandboxAnswer = ",
            r#"export type SeekTarget = { "kind": "end" } | { "kind": "at_ns", ns: number, } | { "kind": "event", thread: number, event: number, };"#,
            r#"{ "arrival": { rip: string, } }"#,
        ] {
            assert!(written.contains(declaration), "{declaration}");
        }
        for (name, fields) in [
            ("SandboxRun", &["env", "cwd", "stdin", "user", "cpus"][..]),
            ("SandboxStdin", &["close"][..]),
            ("SandboxWrite", &["mode", "last"][..]),
            ("SandboxAnswer", &["id"][..]),
            ("Run", &["evaluation"][..]),
        ] {
            let declaration = written
                .split_once(&format!("export type {name} = "))
                .unwrap()
                .1
                .split(';')
                .next()
                .unwrap();
            for field in fields {
                assert!(
                    declaration.contains(&format!("{field}?:")),
                    "{name}.{field}: {declaration}"
                );
            }
        }
    }
}
