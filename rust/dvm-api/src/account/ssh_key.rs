use serde::{Deserialize, Serialize};

/// One of a user's SSH public keys, which open a shell on their running
/// computers. The controller keeps its fingerprint and label, never the
/// private key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SshKey {
    pub id: i64,
    pub label: String,
    /// `SHA256:` and the key's unpadded base64 digest, as `ssh-keygen -l`
    /// prints it.
    pub fingerprint: String,
}

/// A key to add: `POST /api/ssh-keys`, its `public_key` one line of
/// `authorized_keys` with no options, such as `~/.ssh/id_ed25519.pub`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct NewSshKey {
    pub label: String,
    pub public_key: String,
}

/// The signed-in GitHub account's public authentication keys, before import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct GitHubSshKeys {
    pub login: String,
    pub keys: Vec<GitHubSshKey>,
    pub unsupported: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct GitHubSshKey {
    pub label: String,
    pub fingerprint: String,
}

/// Import only these fingerprints, provided GitHub still lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ImportGitHubSshKeys {
    pub fingerprints: Vec<String>,
}

/// Where SSH reaches a running computer, and its host key's fingerprint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SshEndpoint {
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
}

/// `GET /api/ssh-keys`: the user's keys, newest first, and the endpoint,
/// `None` while this deployment serves no SSH.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SshAccess {
    pub endpoint: Option<SshEndpoint>,
    pub keys: Vec<SshKey>,
}
