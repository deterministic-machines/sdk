use std::collections::HashSet;
use std::num::NonZeroU64;

use bbtree::unsync::BBTreeMap;

use serde::{Deserialize, Serialize};

use crate::ImageReference;

/// A prebuilt Compose project, without host paths or build instructions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(deny_unknown_fields)]
pub struct SandboxCompose {
    pub main: String,
    #[cfg_attr(
        feature = "typescript",
        ts(as = "std::collections::HashMap<String, ComposeService>")
    )]
    pub services: BBTreeMap<String, ComposeService>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts", optional_fields = nullable))]
#[serde(deny_unknown_fields)]
pub struct ComposeService {
    pub image: ImageReference,
    pub command: Option<Vec<String>>,
    pub entrypoint: Option<Vec<String>>,
    pub working_dir: Option<String>,
    pub user: Option<String>,
    pub hostname: Option<String>,
    pub network_mode: Option<String>,
    pub shm_size: Option<String>,
    pub expose: Option<Vec<String>>,
    #[serde(default)]
    #[cfg_attr(
        feature = "typescript",
        ts(as = "std::collections::HashMap<String, String>", optional = nullable)
    )]
    pub environment: BBTreeMap<String, String>,
    #[serde(default)]
    #[cfg_attr(
        feature = "typescript",
        ts(as = "std::collections::HashMap<String, ComposeDependency>", optional = nullable)
    )]
    pub depends_on: BBTreeMap<String, ComposeDependency>,
    pub healthcheck: Option<ComposeHealthCheck>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(deny_unknown_fields)]
pub struct ComposeDependency {
    pub condition: ComposeCondition,
    #[serde(default = "required")]
    #[cfg_attr(feature = "typescript", ts(optional = nullable))]
    pub required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum ComposeCondition {
    ServiceStarted,
    ServiceHealthy,
    ServiceCompletedSuccessfully,
}

fn required() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts", optional_fields = nullable))]
#[serde(deny_unknown_fields)]
pub struct ComposeHealthCheck {
    #[serde(default)]
    #[cfg_attr(feature = "typescript", ts(optional = nullable))]
    pub test: Vec<String>,
    #[serde(default)]
    #[cfg_attr(feature = "typescript", ts(optional = nullable))]
    pub disable: bool,
    pub interval: Option<String>,
    pub timeout: Option<String>,
    pub retries: Option<u32>,
    pub start_period: Option<String>,
    pub start_interval: Option<String>,
}

impl SandboxCompose {
    pub(crate) fn check(&self, image: &ImageReference) -> Result<(), String> {
        if !self.services.contains_key(&self.main) {
            return Err(format!("no Compose service named {:?}", self.main));
        }
        if self.services.len() > 256 {
            return Err("a Compose session supports up to 256 services".into());
        }
        let mut names = HashSet::new();
        for (name, service) in &self.services {
            if !name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                || name.len() > 253
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
                || !names.insert(name.to_ascii_lowercase())
            {
                return Err(format!("invalid or ambiguous service name {name:?}"));
            }
            service.check(name, &self.services, (name == &self.main).then_some(image))?;
        }
        Ok(())
    }
}

impl ComposeService {
    fn check(
        &self,
        name: &str,
        services: &BBTreeMap<String, Self>,
        main_image: Option<&ImageReference>,
    ) -> Result<(), String> {
        if main_image.is_some_and(|image| image != &self.image) {
            return Err("the sandbox image must match the main Compose service".into());
        }
        let problem = |reason: &str| format!("Compose service {name:?}: {reason}");
        if let Some(mode) = &self.network_mode {
            let owner = mode
                .strip_prefix("service:")
                .filter(|&owner| owner != name)
                .and_then(|owner| services.get(owner));
            if !owner.is_some_and(|peer| peer.network_mode.is_none()) {
                return Err(problem("expected a peer with its own default network"));
            }
        }
        if self
            .shm_size
            .as_ref()
            .is_some_and(|size| size.parse::<NonZeroU64>().is_err())
        {
            return Err(problem("shm_size must be a positive byte count"));
        }
        if let Some(check) = &self.healthcheck
            && check.enabled()
            && !check.valid_command()
        {
            return Err(problem("expected a CMD or CMD-SHELL healthcheck"));
        }
        if self
            .environment
            .iter()
            .any(|(key, value)| key.is_empty() || key.contains(['=', '\0']) || value.contains('\0'))
        {
            return Err(problem("invalid environment variable"));
        }
        if self
            .command
            .iter()
            .chain(&self.entrypoint)
            .flatten()
            .any(|arg| arg.contains('\0'))
        {
            return Err(problem("invalid command or entrypoint"));
        }
        for (owner, dependency) in &self.depends_on {
            let Some(peer) = services
                .get(owner)
                .filter(|_| owner != name && dependency.required)
            else {
                return Err(problem(&format!("unsupported dependency on {owner:?}")));
            };
            if dependency.condition == ComposeCondition::ServiceHealthy
                && !peer
                    .healthcheck
                    .as_ref()
                    .is_some_and(ComposeHealthCheck::enabled)
            {
                return Err(problem(&format!(
                    "service_healthy needs an enabled healthcheck on {owner:?}"
                )));
            }
        }
        Ok(())
    }
}

impl ComposeHealthCheck {
    fn enabled(&self) -> bool {
        !self.disable && self.test != ["NONE"]
    }

    fn valid_command(&self) -> bool {
        match self.test.as_slice() {
            [mode, command, rest @ ..] if !command.is_empty() => {
                (mode == "CMD" || (mode == "CMD-SHELL" && rest.is_empty()))
                    && !self.test.iter().any(|arg| arg.contains('\0'))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{SandboxDraft, SandboxSpec};
    use serde_json::{Value, json};

    #[test]
    fn a_healthy_dependency_requires_an_enabled_probe() {
        let project = |peer: Value| {
            let draft = serde_json::from_value::<SandboxDraft>(json!({
                "image":"app", "compose":{"main":"main","services":{
                    "main":{"image":"app","depends_on":{"peer":{"condition":"service_healthy"}}},
                    "peer":peer
                }}
            }))
            .unwrap();
            SandboxSpec::try_from(draft)
        };
        for peer in [
            json!({"image":"db"}),
            json!({"image":"db","healthcheck":{"disable":true}}),
            json!({"image":"db","healthcheck":{"test":["NONE"]}}),
            json!({"image":"db","healthcheck":{"test":["CMD"]}}),
            json!({"image":"db","healthcheck":{"test":["CMD-SHELL","ok","extra"]}}),
            json!({"image":"db","healthcheck":{"test":["CMD","true"]},"shm_size":"0"}),
        ] {
            assert!(project(peer).is_err());
        }
        let project =
            project(json!({"image":"db","healthcheck":{"test":["CMD","true"]},"shm_size":"4096"}))
                .unwrap();
        let encoded = serde_json::to_string(&project).unwrap();
        let restored: SandboxSpec = serde_json::from_str(&encoded).unwrap();
        assert_eq!(serde_json::to_string(&restored).unwrap(), encoded);
    }

    #[test]
    fn every_service_uses_a_prebuilt_image_and_the_project_survives_a_round_trip() {
        let draft = |peer: Value| {
            serde_json::from_value::<SandboxDraft>(json!({
                "image":"app", "compose":{"main":"main","services":{
                    "main":{"image":"app","network_mode":"service:peer"}, "peer":peer
                }}
            }))
        };
        for bad in [
            json!({"image":"--help"}),
            json!({"image":"data","volumes":["/:/host"]}),
            json!({"image":"data","build":"."}),
            json!({"image":"data","cap_add":["SYS_PTRACE"]}),
            json!({"image":"data","environment":{"HOME":null}}),
        ] {
            assert!(draft(bad).is_err());
        }
        let mut project =
            draft(json!({"image":"data","healthcheck":{"test":["CMD","true"]}})).unwrap();
        let spec = SandboxSpec::try_from(project.clone()).unwrap();
        assert!(spec.takes_commands());
        let restored: SandboxSpec =
            serde_json::from_slice(&serde_json::to_vec(&spec).unwrap()).unwrap();
        assert_eq!(spec, restored);
        project.image = "different".into();
        assert!(SandboxSpec::try_from(project).is_err());
    }
}
