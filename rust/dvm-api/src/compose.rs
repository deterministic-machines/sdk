use bbtree::unsync::BBTreeMap;

use serde::{Deserialize, Serialize};

use crate::ImageReference;

/// A prebuilt Compose project, without host paths or build instructions.
/// Strings are literal. The controller checks the service graph and startup
/// settings with the same importer that launches the project.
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
        let main = self
            .services
            .get(&self.main)
            .ok_or_else(|| format!("no Compose service named {:?}", self.main))?;
        if &main.image != image {
            return Err("the sandbox image must match the main Compose service".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{SandboxDraft, SandboxSpec};
    use serde_json::{Value, json};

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
        assert_eq!(
            serde_json::to_string(&spec).unwrap(),
            serde_json::to_string(&restored).unwrap()
        );
        let mut absent = project.clone();
        absent.compose.as_mut().unwrap().main = "missing".into();
        assert!(SandboxSpec::try_from(absent).is_err());
        project.image = "different".into();
        assert!(SandboxSpec::try_from(project).is_err());
    }
}
