use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Capacity, SandboxId, Timestamp};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(transparent)]
pub struct BuildId(i64);

impl BuildId {
    pub fn new(id: i64) -> Self {
        Self(id)
    }

    pub fn get(self) -> i64 {
        self.0
    }
}

impl fmt::Display for BuildId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// One package of a flake: `github:owner/repo/<commit>#package`, or, of the
/// source sent with the build, `.#package` or `./directory#package`. It
/// names one content for good: a remote flake must name a whole commit.
/// Without `#package` it is the flake's `default`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[cfg_attr(feature = "typescript", ts(type = "string"))]
#[serde(try_from = "String", into = "String")]
pub struct Installable {
    flake: String,
    package: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidInstallable(String);

impl Installable {
    pub const MOST_BYTES: usize = 1024;

    pub fn parse(text: &str) -> Result<Self, InvalidInstallable> {
        let refused = |why: &str| Err(InvalidInstallable(format!("{text:?} {why}")));
        if text.len() > Self::MOST_BYTES {
            return Err(InvalidInstallable(format!(
                "a flake reference has at most {} bytes",
                Self::MOST_BYTES
            )));
        }
        if text.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return refused("has a space in it");
        }
        let (flake, package) = match text.split_once('#') {
            Some((flake, "")) => (flake, "default"),
            Some(parts) => parts,
            None => (text, "default"),
        };
        if package.contains(['^', '#']) {
            return refused("must name a package, not its outputs: every output is built");
        }
        if is_local(flake) {
            let mut steps = flake.trim_start_matches("./").split('/');
            if flake.contains(['?', '&', '%', '\\']) || steps.any(|step| step == "..") {
                return refused("must name a directory in the source sent");
            }
        } else if !is_pinned(flake)? {
            return refused(
                "must name a whole 40-character commit, as in github:owner/repo/<commit>#package",
            );
        }
        Ok(Self {
            flake: flake.to_owned(),
            package: package.to_owned(),
        })
    }

    /// Whether it is of a source sent with the build.
    pub fn is_local(&self) -> bool {
        is_local(&self.flake)
    }

    pub fn package(&self) -> &str {
        &self.package
    }

    /// The directory in the source its `flake.nix` is in; empty at its root.
    pub fn directory(&self) -> &str {
        self.flake
            .strip_prefix("./")
            .unwrap_or_default()
            .trim_matches('/')
    }
}

fn is_local(flake: &str) -> bool {
    flake == "." || flake.starts_with("./")
}

fn is_pinned(flake: &str) -> Result<bool, InvalidInstallable> {
    let unsupported = || {
        InvalidInstallable(format!(
            "{flake:?} isn't a flake dvm.run can fetch: use github:, gitlab:, sourcehut: or \
             git+https://, or build a local checkout"
        ))
    };
    let (scheme, rest) = flake.split_once(':').ok_or_else(unsupported)?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    match scheme {
        "github" | "gitlab" | "sourcehut" => {
            let parts: Vec<_> = path.split('/').collect();
            Ok(match parts[..] {
                [owner, repo, commit] => !owner.is_empty() && !repo.is_empty() && is_commit(commit),
                _ => false,
            })
        }
        "git+https" => {
            let host = path.trim_start_matches('/').split('/').next();
            if host.is_none_or(|host| host.is_empty() || host.contains('@')) {
                return Err(unsupported());
            }
            Ok(query
                .split('&')
                .filter_map(|field| field.strip_prefix("rev="))
                .any(is_commit))
        }
        _ => Err(unsupported()),
    }
}

fn is_commit(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl fmt::Display for Installable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.flake, self.package)
    }
}

impl TryFrom<String> for Installable {
    type Error = InvalidInstallable;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text)
    }
}

impl From<Installable> for String {
    fn from(installable: Installable) -> Self {
        installable.to_string()
    }
}

/// `POST /api/builds?build=<this, as JSON>`: a package to build. The body is
/// the `source` a local installable is of, a gzipped tar of its files, and
/// otherwise empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct NewBuild {
    pub installable: Installable,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub source: Option<BuildSource>,
    /// Use nothing earlier builds made or saved, and compare the bytes with
    /// those of the last one that made the same derivation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub rebuild: bool,
    #[serde(flatten)]
    pub capacity: Capacity,
}

impl NewBuild {
    /// The most bytes a source may have, compressed.
    pub const MOST_SOURCE_BYTES: usize = 64 * 1024 * 1024;

    pub fn check(&self) -> Result<(), String> {
        match (&self.source, self.installable.is_local()) {
            (Some(source), true) => source.check(),
            (None, false) => Ok(()),
            (None, true) => Err("a local installable needs its source".to_owned()),
            (Some(_), false) => Err("a remote installable takes no source".to_owned()),
        }
    }
}

/// Where a source sent with a build came from. The flake reads it as
/// `self.rev`, `self.revCount` and `self.lastModified`, as it would of the
/// checkout itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BuildSource {
    /// What to call it: its directory's name.
    pub name: String,
    pub commit: Option<String>,
    /// How many commits led to `commit`; `None` in a shallow clone.
    pub commits: Option<u64>,
    /// Whether its files differ from `commit`'s, which `self.rev` then
    /// isn't.
    pub dirty: bool,
    /// Seconds since the Unix epoch.
    pub modified: u64,
}

impl BuildSource {
    fn check(&self) -> Result<(), String> {
        if self.name.is_empty() || self.name.len() > 200 || self.name.contains(char::is_control) {
            return Err("a source's name has 1 to 200 bytes".to_owned());
        }
        if self.commit.as_deref().is_some_and(|it| !is_commit(it)) {
            return Err("a source's commit is a whole one, of 40 characters".to_owned());
        }
        Ok(())
    }
}

/// A package's build. dvm.run makes what it needs in one recorded boot,
/// `inputs`, and builds it alone in the machine's next, `recording`, which
/// has no network from its start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Build {
    pub id: BuildId,
    pub installable: Installable,
    pub source: Option<BuildSource>,
    #[serde(flatten)]
    pub capacity: Capacity,
    pub state: BuildState,
    pub inputs: Option<SandboxId>,
    pub recording: Option<SandboxId>,
    /// The build whose files `inputs` started with, so as to make only what
    /// they lack.
    pub started_from: Option<BuildId>,
    pub derivation: Option<String>,
    /// The build that had made the same derivation already: `recording`,
    /// `outputs` and `artifact` are that one's.
    pub reused: Option<BuildId>,
    pub outputs: Vec<BuildOutput>,
    /// What the build before it that made the same derivation shows of it,
    /// if this one succeeded without reusing one.
    pub earlier: Option<EarlierBuild>,
    pub artifact: Option<BuildArtifact>,
    pub created_at: Timestamp,
    pub ended_at: Option<Timestamp>,
    pub version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BuildState {
    /// Fetching the inputs, or waiting for a runner to.
    Preparing,
    /// Building offline.
    Building,
    Succeeded,
    Failed {
        reason: String,
    },
    Stopped,
}

impl BuildState {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Preparing | Self::Building)
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Building => "building",
            Self::Succeeded => "succeeded",
            Self::Failed { .. } => "failed",
            Self::Stopped => "stopped",
        }
    }
}

/// An earlier build of the same derivation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct EarlierBuild {
    pub id: BuildId,
    /// Whether it made the same bytes, as a reproducible package's builds do.
    pub same: bool,
}

/// One of the derivation's outputs, as Nix names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BuildOutput {
    pub name: String,
    pub path: String,
    /// The SHA-256 of its NAR: `sha256-<base64>`.
    pub nar_hash: String,
    pub nar_bytes: u64,
    /// The store paths outside this build's outputs it still refers to,
    /// which the artifact doesn't have.
    pub references: Vec<String>,
}

impl BuildOutput {
    /// What it is in the artifact and what `nix build` links it as: `out` is
    /// `result`, and `dev` is `result-dev`.
    pub fn link(&self) -> String {
        match self.name.as_str() {
            "out" => "result".to_owned(),
            name => format!("result-{name}"),
        }
    }
}

/// `GET /api/builds/{id}/artifact`: a gzipped tar with each output under its
/// [`BuildOutput::link`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BuildArtifact {
    /// Its file's name, from the derivation's: `hello-2.12.3.tar.gz`.
    pub name: String,
    pub bytes: u64,
    /// In hex.
    pub sha256: String,
}

/// A page of a user's builds, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BuildsPage {
    pub builds: Vec<Build>,
    pub more: bool,
}

/// What `GET /api/builds/{id}/log?offset=` heads its bytes with. While the
/// build goes on, an answer waits a while for bytes past the offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct BuildLogPart {
    /// Whether to ask again: past these bytes there are more, or may be.
    pub more: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "a349d4b3ce421fa2a68b233bf13609665ebf0884";

    #[test]
    fn an_installable_names_one_content() {
        for (text, shown) in [
            (
                format!("github:NixOS/nixpkgs/{COMMIT}#hello"),
                format!("github:NixOS/nixpkgs/{COMMIT}#hello"),
            ),
            (
                format!("github:o/r/{COMMIT}?dir=nix"),
                format!("github:o/r/{COMMIT}?dir=nix#default"),
            ),
            (
                format!("git+https://codeberg.org/o/r?ref=main&rev={COMMIT}#"),
                format!("git+https://codeberg.org/o/r?ref=main&rev={COMMIT}#default"),
            ),
            (".".to_owned(), ".#default".to_owned()),
            ("./nix#tools.cli".to_owned(), "./nix#tools.cli".to_owned()),
        ] {
            assert_eq!(Installable::parse(&text).unwrap().to_string(), shown);
        }
        for text in [
            "",
            "nixpkgs#hello",
            "github:NixOS/nixpkgs#hello",
            "github:NixOS/nixpkgs/nixos-25.11#hello",
            "github:NixOS/nixpkgs/a349d4b#hello",
            "git+https://codeberg.org/o/r#x",
            "git+ssh://git@github.com/o/r#x",
            "path:/etc#x",
            "./../secret#x",
            "./a?dir=b#x",
            ".#hello^out",
            ".#a b",
        ] {
            assert!(Installable::parse(text).is_err(), "{text}");
        }
        let password = format!("git+https://me:key@host/r?rev={COMMIT}#x");
        assert!(Installable::parse(&password).is_err());
    }

    #[test]
    fn a_local_installable_knows_its_directory() {
        for (text, directory) in [
            (".#x", ""),
            ("./#x", ""),
            ("./a/b/#x", "a/b"),
            ("./.nix", ".nix"),
        ] {
            let installable = Installable::parse(text).unwrap();
            assert!(installable.is_local());
            assert_eq!(installable.directory(), directory, "{text}");
        }
    }
}
