mod network;
mod product;
pub use network::SandboxNetwork;
pub use product::Product;

use std::collections::HashSet;
use std::fmt;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::{
    BuildId, Capacity, ImageReference, Run, RunState, SandboxCompose, SandboxId, Timestamp,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Sandbox {
    pub id: SandboxId,
    pub owner: Option<String>,
    pub spec: SandboxSpec,
    pub run: Run,
    #[serde(default)]
    pub branched_from: Option<BranchedFrom>,
    /// The build it is a boot of, which alone drives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub build: Option<BuildId>,
}

/// The sandbox one was branched from, and the point of its recording the
/// branch replayed to: the one asked for until the switch to live lands,
/// then where it landed, at or after it, and when: `recording_ns` into the
/// parent's recording, at `switched_at`, the wall time its billing starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BranchedFrom {
    pub sandbox: SandboxId,
    pub thread: u64,
    pub event: u64,
    pub recording_ns: Option<u64>,
    pub switched_at: Option<Timestamp>,
}

/// `POST /api/sandboxes/{id}/branch`: the point of its recording a new
/// sandbox replays to, then runs live from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BranchSandbox {
    pub thread: u64,
    pub event: u64,
}

/// `POST /api/sandboxes/{id}/branches`: `count` new sandboxes, each a
/// branch at `at`, made together or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BranchMany {
    pub at: BranchSandbox,
    pub count: u32,
}

impl BranchMany {
    /// The most sandboxes one request makes; it makes at least one.
    pub const MAX_COUNT: u32 = 64;
}

/// What `POST /api/sandboxes/{id}/branches` made: its sandboxes, in the
/// order they were admitted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BranchBatch {
    pub sandboxes: Vec<SandboxId>,
}

/// `GET /api/sandboxes/{id}/history`: the tree of branches it is in, from
/// `root`, the sandbox none of them was branched from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxHistory {
    pub root: SandboxId,
    pub nodes: Vec<HistoryNode>,
}

/// A sandbox of a [`SandboxHistory`]. Without a run, it's an ancestor that
/// can't be selected. Where it was branched from, the point that was asked
/// for, and its recording's length are null when unknown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct HistoryNode {
    pub id: SandboxId,
    pub run: Option<Run>,
    pub branched_from: Option<BranchedFrom>,
    pub requested: Option<BranchSandbox>,
    pub length_us: Option<u64>,
}

/// `GET /api/sandboxes/{id}/boots`: the machine a recording belongs to.
/// A machine is the chain of boots from its first recording, `machine`;
/// each reboot or upgrade adds one, and a branch starts a machine of its
/// own. The `boots` still available run oldest first and include `id`.
/// `current` is the latest one admitted, which may be queued or have
/// ended. A reboot of `id` is possible only if `can_reboot`: never for an
/// earlier boot, nor for one whose release or files can't boot again.
/// `upgrade_to` is the newer release an upgrade of `id` must name, missing
/// when there is none to offer it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxBoots {
    pub machine: SandboxId,
    pub current: SandboxId,
    pub boots: Vec<SandboxBoot>,
    pub can_reboot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub upgrade_to: Option<String>,
}

/// `POST /api/sandboxes/{id}/upgrade`: reboot `id` on `release`, which
/// must be the release its [`SandboxBoots`] offers as `upgrade_to`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxUpgrade {
    pub release: String,
}

/// One boot of a [`SandboxBoots`]: its recording, and the DVM release
/// that recorded it, when known. Its run says how it went.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxBoot {
    pub sandbox: SandboxId,
    pub release: Option<String>,
}

impl Sandbox {
    pub fn accepts_shells(&self) -> bool {
        self.build.is_none()
            && self.run.state == RunState::Running
            && self.is_live()
            && self.spec.takes_commands()
    }

    /// The process started and a branch, if any, switched to live.
    pub fn is_live(&self) -> bool {
        matches!(
            self.run.state,
            RunState::Running | RunState::Paused | RunState::Exited { .. }
        ) && self
            .branched_from
            .is_none_or(|from| from.recording_ns.is_some())
    }

    pub fn check_inspectable(&self) -> Result<(), String> {
        self.run.check_inspectable()
    }

    pub fn take(&mut self, changed: &Run) -> bool {
        if changed.id != self.run.id {
            return false;
        }
        if changed.supersedes(&self.run) {
            self.run = changed.clone();
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxesPage {
    pub sandboxes: Vec<Sandbox>,
    pub older: bool,
}

impl SandboxesPage {
    pub const SANDBOXES: usize = 50;

    pub fn summaries(
        &self,
    ) -> impl Iterator<Item = (SandboxId, &'static str, &str, &str, Product)> {
        self.sandboxes.iter().map(|sandbox| {
            let (name, image) = sandbox.spec.summary();
            let state = sandbox.run.state.kind();
            (sandbox.id, state, name, image, sandbox.spec.product())
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct EnvironmentVariable {
    pub name: String,
    pub value: String,
}

impl EnvironmentVariable {
    pub fn is_name(name: &str) -> bool {
        let mut chars = name.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(default)]
pub struct SandboxDraft {
    pub product: Product,
    pub name: String,
    pub image: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional = nullable))]
    pub compose: Option<Box<SandboxCompose>>,
    pub entrypoint: Option<String>,
    pub command: Vec<String>,
    pub environment: Vec<EnvironmentVariable>,
    pub cpus: u32,
    pub memory_mib: u32,
    pub seed: u64,
    pub network: SandboxNetwork,
    /// Keep a session running while none of its commands does, rather than
    /// pausing it until the next one. A program isn't paused either way.
    pub keep_running: bool,
}

impl Default for SandboxDraft {
    fn default() -> Self {
        Self {
            product: Product::default(),
            name: String::new(),
            image: String::new(),
            compose: None,
            entrypoint: None,
            command: Vec::new(),
            environment: Vec::new(),
            cpus: 1,
            memory_mib: 1024,
            seed: 0,
            network: SandboxNetwork::default(),
            keep_running: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(try_from = "SandboxDraft", into = "SandboxDraft")]
#[cfg_attr(feature = "typescript", ts(as = "SandboxDraft"))]
pub struct SandboxSpec {
    product: Product,
    name: String,
    image: ImageReference,
    compose: Option<Box<SandboxCompose>>,
    entrypoint: Option<String>,
    command: Vec<String>,
    environment: Vec<EnvironmentVariable>,
    cpus: u32,
    memory_mib: u32,
    seed: u64,
    network: SandboxNetwork,
    keep_running: bool,
}

impl SandboxSpec {
    pub const CPUS: RangeInclusive<u32> = 1..=16;
    pub const MEMORY_MIB: RangeInclusive<u32> = 128..=16384;
    /// Bounded below 2^53 so JSON numbers pass unmodified across JavaScript clients.
    pub const SEEDS: RangeInclusive<u64> = 0..=(1 << 53) - 1;
    const NAME_LENGTH: usize = 63;
    /// Extra host memory reserved for dvm itself per VM.
    const DVM_OWN_MEMORY_MIB: u64 = 32;

    fn summary(&self) -> (&str, &str) {
        (&self.name, self.image.as_str())
    }

    pub fn product(&self) -> Product {
        self.product
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn image(&self) -> &ImageReference {
        &self.image
    }

    pub fn compose(&self) -> Option<&SandboxCompose> {
        self.compose.as_deref()
    }

    /// Resolve a command's target to its canonical name and configuration.
    /// No name selects the main service. Single-image sessions have no named target.
    pub fn command_service(&self, name: Option<&str>) -> Option<(&str, &crate::ComposeService)> {
        let project = self.compose.as_ref()?;
        let (name, service) = project
            .services
            .get_key_value(name.unwrap_or(&project.main))?;
        Some((name.as_str(), service))
    }

    pub fn entrypoint(&self) -> Option<&str> {
        self.entrypoint.as_deref()
    }

    pub fn command(&self) -> &[String] {
        &self.command
    }

    pub fn takes_commands(&self) -> bool {
        self.command.is_empty() && self.entrypoint.is_none()
    }

    pub fn environment(&self) -> &[EnvironmentVariable] {
        &self.environment
    }

    pub fn cpus(&self) -> u32 {
        self.cpus
    }

    pub fn memory_mib(&self) -> u32 {
        self.memory_mib
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn network(&self) -> &SandboxNetwork {
        &self.network
    }

    pub fn with_network(self, network: SandboxNetwork) -> Result<Self, SpecError> {
        network
            .check()
            .map_err(|problem| SpecError::new(SpecField::Network, problem))?;
        Ok(Self { network, ..self })
    }

    pub fn keep_running(&self) -> bool {
        self.keep_running
    }

    pub fn with_keep_running(self, keep_running: bool) -> Self {
        Self {
            keep_running,
            ..self
        }
    }

    /// Whether it's paused while none of its commands runs.
    pub fn pauses_itself(&self) -> bool {
        self.takes_commands() && !self.keep_running
    }

    pub fn footprint(&self) -> Capacity {
        Capacity {
            cpus: self.cpus,
            memory_mib: Self::memory_footprint_mib(self.memory_mib),
        }
    }

    /// What a sandbox of `memory_mib` takes of its host's.
    pub fn memory_footprint_mib(memory_mib: u32) -> u64 {
        u64::from(memory_mib) + Self::DVM_OWN_MEMORY_MIB
    }

    fn check_name(name: &str) -> Result<(), SpecError> {
        let valid = !name.is_empty()
            && name.len() <= Self::NAME_LENGTH
            && !name.starts_with('-')
            && !name.ends_with('-')
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if valid {
            Ok(())
        } else {
            Err(SpecError::new(
                SpecField::Name,
                "up to 63 lowercase letters, digits and '-', not starting or ending with '-'",
            ))
        }
    }

    fn check_environment(environment: &[EnvironmentVariable]) -> Result<(), SpecError> {
        let mut names = HashSet::new();
        for variable in environment {
            if !EnvironmentVariable::is_name(&variable.name) {
                return Err(SpecError::new(
                    SpecField::Environment,
                    format!(
                        "{:?} isn't a variable name: letters, digits and '_', not starting with a digit",
                        variable.name
                    ),
                ));
            }
            if !names.insert(variable.name.as_str()) {
                return Err(SpecError::new(
                    SpecField::Environment,
                    format!("{} is given twice", variable.name),
                ));
            }
            Self::check_argument(SpecField::Environment, &variable.value)?;
        }
        Ok(())
    }

    fn check_argument(field: SpecField, argument: &str) -> Result<(), SpecError> {
        if argument.contains('\0') {
            Err(SpecError::new(field, "can't contain a NUL character"))
        } else {
            Ok(())
        }
    }

    fn check_range<T: PartialOrd + fmt::Display>(
        field: SpecField,
        value: T,
        range: RangeInclusive<T>,
    ) -> Result<(), SpecError> {
        if range.contains(&value) {
            Ok(())
        } else {
            Err(SpecError::new(
                field,
                format!("{value} is outside {}..={}", range.start(), range.end()),
            ))
        }
    }
}

impl TryFrom<SandboxDraft> for SandboxSpec {
    type Error = SpecError;

    fn try_from(draft: SandboxDraft) -> Result<Self, Self::Error> {
        if !draft.name.is_empty() {
            Self::check_name(&draft.name)?;
        }
        let image = ImageReference::try_from(draft.image)
            .map_err(|error| SpecError::new(SpecField::Image, error.to_string()))?;
        if let Some(project) = &draft.compose {
            if draft.entrypoint.is_some()
                || !draft.command.is_empty()
                || !draft.environment.is_empty()
            {
                return Err(SpecError::new(
                    SpecField::Compose,
                    "set command, entrypoint and environment on the Compose services",
                ));
            }
            project
                .check(&image)
                .map_err(|reason| SpecError::new(SpecField::Compose, reason))?;
        }
        let name = match draft.name {
            name if name.is_empty() => image.sandbox_name(),
            name => name,
        };
        if let Some(entrypoint) = &draft.entrypoint {
            if entrypoint.is_empty() {
                return Err(SpecError::new(SpecField::Entrypoint, "is empty"));
            }
            Self::check_argument(SpecField::Entrypoint, entrypoint)?;
        }
        for argument in &draft.command {
            Self::check_argument(SpecField::Command, argument)?;
        }
        Self::check_environment(&draft.environment)?;
        Self::check_range(SpecField::Cpus, draft.cpus, Self::CPUS)?;
        Self::check_range(SpecField::Memory, draft.memory_mib, Self::MEMORY_MIB)?;
        Self::check_range(SpecField::Seed, draft.seed, Self::SEEDS)?;
        draft
            .network
            .check()
            .map_err(|problem| SpecError::new(SpecField::Network, problem))?;
        Ok(Self {
            product: draft.product,
            name,
            image,
            compose: draft.compose,
            entrypoint: draft.entrypoint,
            command: draft.command,
            environment: draft.environment,
            cpus: draft.cpus,
            memory_mib: draft.memory_mib,
            seed: draft.seed,
            network: draft.network,
            keep_running: draft.keep_running,
        })
    }
}

impl From<SandboxSpec> for SandboxDraft {
    fn from(spec: SandboxSpec) -> Self {
        Self {
            product: spec.product,
            name: spec.name,
            image: spec.image.into(),
            compose: spec.compose,
            entrypoint: spec.entrypoint,
            command: spec.command,
            environment: spec.environment,
            cpus: spec.cpus,
            memory_mib: spec.memory_mib,
            seed: spec.seed,
            network: spec.network,
            keep_running: spec.keep_running,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {problem}")]
pub struct SpecError {
    field: SpecField,
    problem: String,
}

impl SpecError {
    fn new(field: SpecField, problem: impl Into<String>) -> Self {
        Self {
            field,
            problem: problem.into(),
        }
    }

    pub fn field(&self) -> SpecField {
        self.field
    }

    pub fn problem(&self) -> &str {
        &self.problem
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecField {
    Name,
    Image,
    Compose,
    Entrypoint,
    Command,
    Environment,
    Cpus,
    Memory,
    Seed,
    Network,
}

impl fmt::Display for SpecField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Name => "name",
            Self::Image => "image",
            Self::Compose => "compose",
            Self::Entrypoint => "entrypoint",
            Self::Command => "command",
            Self::Environment => "environment",
            Self::Cpus => "cpus",
            Self::Memory => "memory",
            Self::Seed => "seed",
            Self::Network => "network",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RunId;
    use serde_json::json;

    #[test]
    fn only_a_spec_without_a_program_takes_commands() {
        for (command, entrypoint, takes_commands) in [
            (vec![], None, true),
            (vec!["echo".to_owned()], None, false),
            (vec![], Some("/bin/sh".to_owned()), false),
            (vec!["hi".to_owned()], Some("/bin/echo".to_owned()), false),
        ] {
            let spec = SandboxSpec::try_from(SandboxDraft {
                command,
                entrypoint,
                ..draft()
            })
            .unwrap();
            assert_eq!(spec.takes_commands(), takes_commands);
        }
    }

    fn draft() -> SandboxDraft {
        SandboxDraft {
            name: "hello".to_owned(),
            image: "alpine:3.20".to_owned(),
            command: vec!["echo".to_owned(), "hi".to_owned()],
            environment: vec![EnvironmentVariable {
                name: "RUST_LOG".to_owned(),
                value: "debug".to_owned(),
            }],
            ..SandboxDraft::default()
        }
    }

    fn refused_field(change: impl FnOnce(&mut SandboxDraft)) -> SpecField {
        let mut draft = draft();
        change(&mut draft);
        SandboxSpec::try_from(draft).unwrap_err().field()
    }

    #[test]
    fn a_draft_becomes_a_spec_and_back() {
        let spec = SandboxSpec::try_from(draft()).unwrap();
        assert_eq!(spec.image().as_str(), "alpine:3.20");
        assert_eq!(spec.summary(), (spec.name(), "alpine:3.20"));
        assert_eq!(SandboxDraft::from(spec), draft());
    }

    #[test]
    fn a_draft_needs_only_its_image() {
        let draft: SandboxDraft =
            serde_json::from_str(r#"{"image":"ghcr.io/owner/my_app:1"}"#).unwrap();
        let spec = SandboxSpec::try_from(draft).unwrap();
        assert_eq!(
            SandboxDraft::from(spec.clone()),
            SandboxDraft {
                name: "my-app".to_owned(),
                image: "ghcr.io/owner/my_app:1".to_owned(),
                ..SandboxDraft::default()
            }
        );
        assert!(spec.command().is_empty() && spec.entrypoint().is_none());
    }

    #[test]
    fn each_field_is_checked() {
        let network = |d: &mut SandboxDraft| {
            d.network = SandboxNetwork::Allowlist {
                allow: vec!["::1".into()],
            }
        };
        assert_eq!(refused_field(network), SpecField::Network);
        assert_eq!(refused_field(|d| d.name = "Hello".into()), SpecField::Name);
        assert_eq!(refused_field(|d| d.name = "-a".into()), SpecField::Name);
        assert_eq!(refused_field(|d| d.name = "a".repeat(64)), SpecField::Name);
        assert_eq!(
            refused_field(|d| d.image = "--volume=/:/h".into()),
            SpecField::Image
        );
        assert_eq!(
            refused_field(|d| d.entrypoint = Some(String::new())),
            SpecField::Entrypoint
        );
        assert_eq!(
            refused_field(|d| d.command.push("a\0b".into())),
            SpecField::Command
        );
        assert_eq!(
            refused_field(|d| d.environment[0].name = "1A".into()),
            SpecField::Environment
        );
        assert_eq!(
            refused_field(|d| d.environment.push(d.environment[0].clone())),
            SpecField::Environment
        );
        assert_eq!(refused_field(|d| d.cpus = 0), SpecField::Cpus);
        assert_eq!(refused_field(|d| d.memory_mib = 64), SpecField::Memory);
        assert_eq!(refused_field(|d| d.seed = 1 << 53), SpecField::Seed);
    }

    #[test]
    fn deserializing_checks() {
        let json = serde_json::to_string(&draft()).unwrap();
        let spec: SandboxSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(spec, SandboxSpec::try_from(draft()).unwrap());

        let invalid = serde_json::to_string(&SandboxDraft {
            cpus: 64,
            ..draft()
        })
        .unwrap();
        assert!(serde_json::from_str::<SandboxSpec>(&invalid).is_err());
    }

    #[test]
    fn a_sandbox_keeps_the_newer_copy_of_its_run() {
        let run = |id: i64, state: RunState, version: u64| Run {
            id: RunId::new(id),
            state,
            runner: None,
            created_at: Timestamp::from_unix_millis(0),
            started_at: None,
            ended_at: None,
            has_timeline: false,
            inspectable: false,
            branchable: false,
            idle: false,
            cost: 0,
            outdated: false,
            spec_version: 0,
            version,
            evaluation: None,
        };
        let mut sandbox = Sandbox {
            id: SandboxId::new(1),
            owner: None,
            spec: SandboxSpec::try_from(draft()).unwrap(),
            run: run(1, RunState::Queued, 1),
            branched_from: None,
            build: None,
        };
        assert_eq!(sandbox.run.clone().active_version(), Ok(1));
        assert!(sandbox.take(&run(1, RunState::Running, 2)));
        assert_eq!(sandbox.run.clone().active_version(), Ok(2));
        assert_eq!(sandbox.run.state, RunState::Running);
        assert!(sandbox.take(&run(1, RunState::Queued, 0)));
        assert_eq!(sandbox.run.state, RunState::Running);
        assert!(!sandbox.take(&run(2, RunState::Running, 3)));
        assert!(sandbox.take(&run(1, RunState::Stopped, 3)));
        assert_eq!(sandbox.run.active_version(), Err(RunState::Stopped));
    }

    #[test]
    fn inspectability_reports_why_not() {
        let sandbox = |state: RunState, inspectable: bool, outdated: bool| Sandbox {
            id: SandboxId::new(1),
            owner: None,
            spec: SandboxSpec::try_from(draft()).unwrap(),
            run: Run {
                id: RunId::new(1),
                state,
                runner: Some("test".to_owned()),
                created_at: Timestamp::from_unix_millis(0),
                started_at: None,
                ended_at: None,
                has_timeline: true,
                inspectable,
                branchable: false,
                idle: false,
                cost: 0,
                outdated,
                spec_version: 0,
                version: 0,
                evaluation: None,
            },
            branched_from: None,
            build: None,
        };
        assert!(
            sandbox(RunState::Stopped, false, false)
                .check_inspectable()
                .unwrap_err()
                .contains("stopped")
        );
        assert!(
            sandbox(RunState::Exited { code: 0 }, false, true)
                .check_inspectable()
                .unwrap_err()
                .contains("older dvm")
        );
        assert_eq!(
            sandbox(RunState::Exited { code: 3 }, true, false).check_inspectable(),
            Ok(())
        );
    }

    #[test]
    fn many_branches_are_asked_for_as_one_point_and_a_count() {
        let asked = BranchMany {
            at: BranchSandbox {
                thread: 7,
                event: 10,
            },
            count: BranchMany::MAX_COUNT,
        };
        assert_eq!(
            serde_json::to_value(asked).unwrap(),
            json!({"at": {"thread": 7, "event": 10}, "count": 64})
        );
    }

    #[test]
    fn an_ancestor_without_a_run_has_only_its_id() {
        let history: SandboxHistory = serde_json::from_value(json!({
            "root": 1,
            "nodes": [
                {"id": 1, "run": null, "branched_from": null, "requested": null, "length_us": null},
                {"id": 2},
            ],
        }))
        .unwrap();
        let ancestor = |id| HistoryNode {
            id: SandboxId::new(id),
            run: None,
            branched_from: None,
            requested: None,
            length_us: None,
        };
        assert_eq!(
            history,
            SandboxHistory {
                root: SandboxId::new(1),
                nodes: vec![ancestor(1), ancestor(2)],
            }
        );
    }

    #[test]
    fn boots_read_as_the_controller_writes_them() {
        let boots: SandboxBoots = serde_json::from_str(
            r#"{"machine":42,"current":44,"can_reboot":true,
                "boots":[{"sandbox":42,"release":"0.9.1"},{"sandbox":44,"release":null}]}"#,
        )
        .unwrap();
        assert_eq!(
            boots,
            SandboxBoots {
                machine: SandboxId::new(42),
                current: SandboxId::new(44),
                boots: vec![
                    SandboxBoot {
                        sandbox: SandboxId::new(42),
                        release: Some("0.9.1".into()),
                    },
                    SandboxBoot {
                        sandbox: SandboxId::new(44),
                        release: None,
                    },
                ],
                can_reboot: true,
                upgrade_to: None,
            }
        );
        let written = serde_json::to_string(&boots).unwrap();
        assert!(!written.contains("upgrade_to"), "{written}");
        assert_eq!(
            serde_json::from_str::<SandboxBoots>(&written).unwrap(),
            boots
        );

        let offered = SandboxBoots {
            upgrade_to: Some("dvm-2026-12-20-1".into()),
            ..boots
        };
        let written = serde_json::to_value(&offered).unwrap();
        assert_eq!(written["upgrade_to"], "dvm-2026-12-20-1");
        assert_eq!(
            serde_json::from_value::<SandboxBoots>(written).unwrap(),
            offered
        );
    }

    #[test]
    fn an_upgrade_names_its_release() {
        let upgrade = SandboxUpgrade {
            release: "dvm-2026-12-20-1".into(),
        };
        let written = serde_json::to_string(&upgrade).unwrap();
        assert_eq!(written, r#"{"release":"dvm-2026-12-20-1"}"#);
        assert_eq!(
            serde_json::from_str::<SandboxUpgrade>(&written).unwrap(),
            upgrade
        );
        assert!(serde_json::from_str::<SandboxUpgrade>("{}").is_err());
    }
}
