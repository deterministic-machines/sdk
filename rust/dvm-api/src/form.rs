use crate::{EnvironmentVariable, SandboxDraft, SandboxNetwork, SandboxSpec, SpecField};
use serde::{Deserialize, Serialize};
/// The new-sandbox form as a person types it: the text a draft is read
/// from. The panel sends it to `POST /api/sandboxes/check` as it's typed,
/// so the form is read and checked by this code alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxForm {
    pub name: String,
    pub image: String,
    /// In place of the image's entrypoint, unless blank.
    pub entrypoint: String,
    /// Split as a shell would.
    pub command: String,
    /// A variable with neither a name nor a value is left out.
    pub environment: Vec<EnvironmentVariable>,
    pub cpus: u32,
    pub memory_mib: u32,
    /// A whole number, as typed.
    pub seed: String,
}

/// What `POST /api/sandboxes/check` answers of a [`SandboxForm`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FormCheck {
    /// The draft to create, and the shell command that runs it.
    Valid {
        draft: SandboxDraft,
        command_line: String,
    },
    /// Why the form isn't a spec yet, and the field to mark.
    Invalid { field: FormField, problem: String },
}

/// A field of the new-sandbox form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum FormField {
    Name,
    Image,
    Entrypoint,
    Command,
    Environment,
    Cpus,
    Memory,
    Seed,
    /// Not on the form, which makes public sandboxes.
    Network,
}

impl From<SpecField> for FormField {
    fn from(field: SpecField) -> Self {
        match field {
            SpecField::Name => Self::Name,
            SpecField::Image | SpecField::Compose => Self::Image,
            SpecField::Entrypoint => Self::Entrypoint,
            SpecField::Command => Self::Command,
            SpecField::Environment => Self::Environment,
            SpecField::Cpus => Self::Cpus,
            SpecField::Memory => Self::Memory,
            SpecField::Seed => Self::Seed,
            SpecField::Network => Self::Network,
        }
    }
}

impl SandboxForm {
    pub fn spec(&self) -> Result<SandboxSpec, (FormField, String)> {
        let command = shlex::split(&self.command).ok_or_else(|| {
            (
                FormField::Command,
                "command: a quote isn't closed".to_owned(),
            )
        })?;
        let seed = self.seed.trim().parse().map_err(|_| {
            (
                FormField::Seed,
                "seed: a whole number, 0 or more".to_owned(),
            )
        })?;
        let entrypoint = Some(self.entrypoint.trim())
            .filter(|entrypoint| !entrypoint.is_empty())
            .map(str::to_owned);
        let environment = self
            .environment
            .iter()
            .filter(|variable| !variable.name.is_empty() || !variable.value.is_empty())
            .cloned()
            .collect();
        let draft = SandboxDraft {
            name: self.name.trim().to_owned(),
            image: self.image.trim().to_owned(),
            compose: None,
            entrypoint,
            command,
            environment,
            cpus: self.cpus,
            memory_mib: self.memory_mib,
            seed,
            network: SandboxNetwork::default(),
        };
        SandboxSpec::try_from(draft)
            .map_err(|refused| (refused.field().into(), refused.to_string()))
    }
}
