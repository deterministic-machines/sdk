#![cfg(all(feature = "cli", unix))]

use std::fs;
use std::future::IntoFuture;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use dvm_run::api::{
    Build, BuildArtifact, BuildId, BuildLogPart, BuildOutput, BuildState, EarlierBuild, NewBuild,
    SandboxId, Timestamp, encode_frame,
};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::sync::Notify;

const COMMIT: &str = "a349d4b3ce421fa2a68b233bf13609665ebf0884";

type Asked = Arc<Mutex<Vec<(NewBuild, Bytes)>>>;
type Files = Vec<(String, u32, String)>;

#[derive(serde::Deserialize)]
struct Creating {
    build: String,
}

#[derive(serde::Deserialize)]
struct Following {
    offset: usize,
}

struct Platform {
    url: String,
    asked: Asked,
    downloading: Arc<Notify>,
    cache: TempDir,
}

fn artifact() -> Vec<u8> {
    let compressed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut archive = tar::Builder::new(compressed);
    let mut directory = tar::Header::new_gnu();
    directory.set_entry_type(tar::EntryType::Directory);
    directory.set_mode(0o755);
    directory.set_size(0);
    for path in ["result", "result/bin"] {
        archive
            .append_data(&mut directory.clone(), path, &[][..])
            .unwrap();
    }
    let mut tool = tar::Header::new_gnu();
    tool.set_mode(0o755);
    tool.set_size(2);
    archive
        .append_data(&mut tool, "result/bin/tool", &b"#!"[..])
        .unwrap();
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    archive
        .append_link(&mut link, "result/bin/alias", "tool")
        .unwrap();
    let mut doc = tar::Header::new_gnu();
    doc.set_mode(0o644);
    doc.set_size(3);
    archive
        .append_data(&mut doc, "result-doc", &b"doc"[..])
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap()
}

fn output(name: &str) -> BuildOutput {
    BuildOutput {
        name: name.to_owned(),
        path: format!("/nix/store/aaa-tool-{name}"),
        nar_hash: "sha256-AAAA".to_owned(),
        nar_bytes: 10,
        references: Vec::new(),
    }
}

fn build(request: &NewBuild, state: BuildState, archive: &[u8]) -> Build {
    let hash = Sha256::digest(archive);
    let succeeded = state == BuildState::Succeeded;
    Build {
        id: BuildId::new(4),
        installable: request.installable.clone(),
        source: request.source.clone(),
        capacity: request.capacity,
        inputs: Some(SandboxId::new(8)),
        recording: (!state.is_active()).then(|| SandboxId::new(9)),
        started_from: None,
        derivation: None,
        reused: None,
        outputs: if succeeded {
            vec![output("out"), output("doc")]
        } else {
            Vec::new()
        },
        earlier: (succeeded && request.rebuild).then(|| EarlierBuild {
            id: BuildId::new(3),
            same: archive == artifact(),
        }),
        artifact: succeeded.then(|| BuildArtifact {
            name: "tool.tar.gz".to_owned(),
            bytes: archive.len() as u64,
            sha256: hash.iter().map(|b| format!("{b:02x}")).collect(),
        }),
        state,
        created_at: Timestamp::from_unix_millis(0),
        ended_at: None,
        version: 1,
    }
}

async fn platform(state: BuildState) -> Platform {
    serving(state, artifact(), Some(artifact())).await
}

/// A dvm.run whose builds end in `state`, having made `made`, and which
/// answers a download with `served`, or not at all.
async fn serving(state: BuildState, made: Vec<u8>, served: Option<Vec<u8>>) -> Platform {
    let asked = Asked::default();
    let (creating, reading) = (Arc::clone(&asked), Arc::clone(&asked));
    let stopping = Arc::clone(&asked);
    let goes_on = state.is_active();
    let downloading = Arc::new(Notify::new());
    let asked_for = Arc::clone(&downloading);
    let router = Router::new()
        .route(
            "/api/builds",
            post(
                move |Query(query): Query<Creating>, source: Bytes| async move {
                    let request: NewBuild = serde_json::from_str(&query.build).unwrap();
                    let queued = build(&request, BuildState::Preparing, &[]);
                    creating.lock().unwrap().push((request, source));
                    (StatusCode::CREATED, Json(queued))
                },
            ),
        )
        .route(
            "/api/builds/4/log",
            get(move |Query(query): Query<Following>| async move {
                let log = b"evaluating\nbuilding\n";
                let from = query.offset;
                if from == log.len() && goes_on {
                    std::future::pending::<()>().await;
                }
                let to = (from + 11).min(log.len());
                encode_frame(
                    &BuildLogPart {
                        more: goes_on || to < log.len(),
                    },
                    &log[from..to],
                )
            }),
        )
        .route(
            "/api/builds/4",
            get(move || async move {
                let asked = reading.lock().unwrap();
                Json(build(&asked.last().unwrap().0, state, &made))
            }),
        )
        .route(
            "/api/builds/4/stop",
            post(move || async move {
                let asked = stopping.lock().unwrap();
                Json(build(&asked.last().unwrap().0, BuildState::Stopped, &[]))
            }),
        )
        .route(
            "/api/builds/4/artifact",
            get(move || async move {
                asked_for.notify_one();
                match served {
                    Some(served) => served,
                    None => std::future::pending().await,
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, router).into_future());
    Platform {
        url,
        asked,
        downloading,
        cache: tempfile::tempdir().unwrap(),
    }
}

impl Platform {
    fn command(&self, directory: &Path, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dvm"));
        command
            .args(["--api-url", &self.url, "build"])
            .args(arguments)
            .current_dir(directory)
            .env("DVM_API_KEY", "dvm_test")
            .env("XDG_CACHE_HOME", self.cache.path());
        command
    }

    async fn dvm(&self, directory: &Path, arguments: &[&str]) -> Output {
        let mut command = self.command(directory, arguments);
        tokio::task::spawn_blocking(move || command.output().unwrap())
            .await
            .unwrap()
    }

    fn asked(&self) -> Vec<(NewBuild, Bytes)> {
        self.asked.lock().unwrap().clone()
    }
}

fn git(directory: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(arguments)
        .env("GIT_COMMITTER_DATE", "1700000000 +0000")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn checkout() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir_all(root.join("nix/src")).unwrap();
    fs::write(root.join("nix/flake.nix"), "{}").unwrap();
    fs::write(root.join("run.sh"), "#!/bin/sh").unwrap();
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("../run.sh", root.join("nix/run")).unwrap();
    fs::write(root.join("gone"), "").unwrap();
    git(root, &["init", "--quiet"]);
    git(root, &["add", "."]);
    git(root, &["commit", "--quiet", "-m", "first"]);
    directory
}

/// Each file sent: its mode, and its contents or what it links to.
fn sent(source: &[u8]) -> Files {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(source));
    let mut files: Files = archive
        .entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_str().unwrap().to_owned();
            let mode = entry.header().mode().unwrap();
            let contents = match entry.link_name().unwrap() {
                Some(target) => target.to_str().unwrap().to_owned(),
                None => std::io::read_to_string(&mut entry).unwrap(),
            };
            (path, mode, contents)
        })
        .collect();
    files.sort();
    files
}

fn files(expected: &[(&str, u32, &str)]) -> Files {
    expected
        .iter()
        .map(|&(path, mode, contents)| (path.to_owned(), mode, contents.to_owned()))
        .collect()
}

#[tokio::test]
async fn a_checkout_is_sent_as_git_tracks_it_and_its_outputs_are_unpacked() {
    let platform = platform(BuildState::Succeeded).await;
    let checkout = checkout();
    let root = checkout.path();

    let built = platform
        .dvm(&root.join("nix/src"), &["-o", "out/tool"])
        .await;
    assert!(built.status.success(), "{built:?}");
    let (request, source) = platform.asked().remove(0);
    assert_eq!(request.installable.to_string(), "./nix#default");
    let clean = request.source.unwrap();
    assert!(clean.commit.is_some());
    assert_eq!(
        (clean.commits, clean.dirty, clean.modified),
        (Some(1), false, 1_700_000_000)
    );
    assert_eq!(
        sent(&source),
        files(&[
            ("gone", 0o644, ""),
            ("nix/flake.nix", 0o644, "{}"),
            ("nix/run", 0o777, "../run.sh"),
            ("run.sh", 0o755, "#!/bin/sh"),
        ])
    );

    assert_eq!(built.stdout, b"out/tool\nout/tool-doc\n");
    let log = String::from_utf8(built.stderr).unwrap();
    assert!(log.contains("evaluating\nbuilding\n"), "{log}");
    let out = root.join("nix/src/out");
    let tool = fs::metadata(out.join("tool/bin/tool")).unwrap();
    assert_eq!(tool.permissions().mode() & 0o777, 0o755);
    assert_eq!(
        fs::read_link(out.join("tool/bin/alias")).unwrap(),
        Path::new("tool")
    );
    assert_eq!(fs::read(out.join("tool-doc")).unwrap(), b"doc");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2);

    fs::write(root.join("nix/flake.nix"), "{ }").unwrap();
    fs::write(root.join("secret"), "untracked").unwrap();
    fs::remove_file(root.join("gone")).unwrap();
    let saved = platform
        .dvm(
            root,
            &["./nix#tool", "--rebuild", "--archive", "tool.tar.gz"],
        )
        .await;
    assert!(saved.status.success(), "{saved:?}");
    let log = String::from_utf8(saved.stderr).unwrap();
    assert!(log.contains("Build 3 made the same bytes"), "{log}");
    assert_eq!(fs::read(root.join("tool.tar.gz")).unwrap(), artifact());
    let (request, source) = platform.asked().remove(1);
    assert_eq!(request.installable.to_string(), "./nix#tool");
    assert!(request.source.unwrap().dirty);
    assert_eq!(
        sent(&source),
        files(&[
            ("nix/flake.nix", 0o644, "{ }"),
            ("nix/run", 0o777, "../run.sh"),
            ("run.sh", 0o755, "#!/bin/sh"),
        ])
    );
}

/// A directory with a file of the user's in `mine`, a `result` that links to
/// it, and an archive.
fn workspace() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("mine")).unwrap();
    fs::write(root.join("mine/work"), "work").unwrap();
    symlink("mine", root.join("result")).unwrap();
    fs::write(root.join("tool.tar.gz"), "older").unwrap();
    directory
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_build_again_replaces_its_links_and_never_what_they_led_to() {
    let platform = platform(BuildState::Succeeded).await;
    let directory = workspace();
    let root = directory.path();
    let remote = format!("github:o/r/{COMMIT}#tool");
    let mut before = Path::new("mine").to_owned();
    for _ in 0..2 {
        let built = platform.dvm(root, &[&remote, "--out", "result/"]).await;
        assert!(built.status.success(), "{built:?}");
        let now = fs::read_link(root.join("result")).unwrap();
        assert_ne!(now, before);
        assert!(root.join(&before).exists());
        assert!(root.join("result/bin/tool").is_file());
        assert_eq!(fs::read(root.join("result-doc")).unwrap(), b"doc");
        before = now;
    }
    assert_eq!(fs::read(root.join("mine/work")).unwrap(), b"work");
    assert_eq!(names(root), ["mine", "result", "result-doc", "tool.tar.gz"]);
    let (request, source) = platform.asked().remove(1);
    assert_eq!(request.installable.to_string(), remote);
    assert!(request.source.is_none() && source.is_empty());
}

#[tokio::test]
async fn what_is_not_a_link_is_never_replaced() {
    let platform = platform(BuildState::Succeeded).await;
    let directory = workspace();
    let root = directory.path();
    let remote = format!("github:o/r/{COMMIT}#tool");
    for arguments in [["--out", "mine"], ["--out", "."], ["--archive", "mine"]] {
        let refused = platform
            .dvm(root, &[&remote, arguments[0], arguments[1]])
            .await;
        assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    }
    assert!(platform.asked().is_empty());

    // Only the build tells that it has a `doc`.
    fs::create_dir(root.join("result-doc")).unwrap();
    fs::write(root.join("result-doc/work"), "work").unwrap();
    let refused = platform.dvm(root, &[&remote]).await;
    assert_eq!(refused.status.code(), Some(1));
    let log = String::from_utf8(refused.stderr).unwrap();
    assert!(log.contains("result-doc exists"), "{log}");
    assert_eq!(fs::read(root.join("result-doc/work")).unwrap(), b"work");
    assert_eq!(fs::read(root.join("mine/work")).unwrap(), b"work");
    let result = fs::read_link(root.join("result")).unwrap();
    assert_eq!(result, Path::new("mine"));
}

#[tokio::test]
async fn a_download_that_is_not_whole_changes_nothing() {
    let whole = artifact();
    let cut = whole[..whole.len() / 2].to_vec();
    let garbage = b"not an archive".to_vec();
    let empty = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let empty = tar::Builder::new(empty).into_inner().unwrap();
    let empty = empty.finish().unwrap();
    for (made, served, why) in [
        (whole, cut, "arrived damaged"),
        (garbage.clone(), garbage, "dvm:"),
        (empty.clone(), empty, "lacks the output out"),
    ] {
        let damaged = made != served;
        let platform = serving(BuildState::Succeeded, made, Some(served)).await;
        let directory = workspace();
        let root = directory.path();
        let remote = format!("github:o/r/{COMMIT}#tool");
        let failed = platform.dvm(root, &[&remote]).await;
        assert_eq!(failed.status.code(), Some(1));
        let log = String::from_utf8(failed.stderr).unwrap();
        assert!(log.contains(why), "{log}");
        if damaged {
            let failed = platform
                .dvm(root, &[&remote, "--archive", "tool.tar.gz"])
                .await;
            assert_eq!(failed.status.code(), Some(1));
        }
        assert_eq!(names(root), ["mine", "result", "tool.tar.gz"]);
        assert_eq!(fs::read(root.join("tool.tar.gz")).unwrap(), b"older");
        assert_eq!(fs::read(root.join("result/work")).unwrap(), b"work");
        let kept = platform.cache.path().join("dvm/builds");
        assert!(!kept.exists() || names(&kept).is_empty());
    }
}

#[tokio::test]
async fn a_rebuild_that_made_other_bytes_fails_with_them_saved() {
    let other = b"other".to_vec();
    let platform = serving(BuildState::Succeeded, other.clone(), Some(other.clone())).await;
    let directory = tempfile::tempdir().unwrap();
    let remote = format!("github:o/r/{COMMIT}");
    let arguments = [&remote, "--rebuild", "--archive", "tool.tar.gz"];
    let failed = platform.dvm(directory.path(), &arguments).await;
    assert_eq!(failed.status.code(), Some(1));
    let log = String::from_utf8(failed.stderr).unwrap();
    assert!(log.contains("build 3 made other bytes"), "{log}");
    assert_eq!(
        fs::read(directory.path().join("tool.tar.gz")).unwrap(),
        other
    );
}

#[tokio::test]
async fn a_failed_build_fails_with_its_reason() {
    let platform = platform(BuildState::Failed {
        reason: "error: builder failed with exit code 3".to_owned(),
    })
    .await;
    let directory = tempfile::tempdir().unwrap();
    let remote = format!("github:o/r/{COMMIT}");
    let failed = platform.dvm(directory.path(), &[&remote]).await;
    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stdout.is_empty());
    let log = String::from_utf8(failed.stderr).unwrap();
    assert!(log.contains("builder failed with exit code 3"), "{log}");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn a_command_that_is_ended_stops_its_build() {
    let platform = platform(BuildState::Building).await;
    let directory = tempfile::tempdir().unwrap();
    let remote = format!("github:o/r/{COMMIT}");
    for (signal, code) in [("-INT", 130), ("-TERM", 143)] {
        let mut command = platform.command(directory.path(), &[&remote]);
        let ended = tokio::task::spawn_blocking(move || {
            let mut dvm = command.stderr(Stdio::piped()).spawn().unwrap();
            let mut log = BufReader::new(dvm.stderr.take().unwrap()).lines();
            assert!(log.any(|line| line.unwrap() == "building"));
            let pid = dvm.id().to_string();
            assert!(
                Command::new("kill")
                    .args([signal, &pid])
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(log.next().unwrap().unwrap(), "Stopped build 4.");
            dvm.wait().unwrap()
        });
        assert_eq!(ended.await.unwrap().code(), Some(code));
    }
}

#[tokio::test]
async fn a_command_ended_while_it_downloads_ends_and_changes_nothing() {
    let platform = serving(BuildState::Succeeded, artifact(), None).await;
    let directory = workspace();
    let root = directory.path();
    let remote = format!("github:o/r/{COMMIT}#tool");
    for (signal, code) in [("-INT", 130), ("-TERM", 143)] {
        let mut dvm = platform
            .command(root, &[&remote, "--archive", "tool.tar.gz"])
            .spawn()
            .unwrap();
        platform.downloading.notified().await;
        let sent = Command::new("kill")
            .args([signal, &dvm.id().to_string()])
            .status();
        assert!(sent.unwrap().success());
        let ended = tokio::task::spawn_blocking(move || dvm.wait().unwrap());
        assert_eq!(ended.await.unwrap().code(), Some(code));
        assert_eq!(names(root), ["mine", "result", "tool.tar.gz"]);
        assert_eq!(fs::read(root.join("tool.tar.gz")).unwrap(), b"older");
    }
}

#[tokio::test]
async fn what_cannot_be_reproduced_is_refused_before_it_is_sent() {
    let platform = platform(BuildState::Succeeded).await;
    let checkout = checkout();
    let root = checkout.path();
    fs::create_dir(root.join("new")).unwrap();
    fs::write(root.join("new/flake.nix"), "{}").unwrap();
    for (reference, reason) in [
        ("nixpkgs#hello", "flake registry"),
        ("github:NixOS/nixpkgs#hello", "40-character commit"),
        (
            "github:NixOS/nixpkgs/nixos-25.11#hello",
            "40-character commit",
        ),
        ("./new", "git add"),
        (".", "no flake.nix"),
    ] {
        let refused = platform.dvm(root, &[reference]).await;
        assert_eq!(refused.status.code(), Some(1), "{reference}");
        let log = String::from_utf8(refused.stderr).unwrap();
        assert!(log.contains(reason), "{reference}: {log}");
    }
    assert!(platform.asked().is_empty());
}

#[tokio::test]
async fn outside_of_git_the_whole_directory_is_sent() {
    let platform = platform(BuildState::Succeeded).await;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir_all(root.join("src/empty")).unwrap();
    fs::write(root.join("flake.nix"), "{}").unwrap();
    fs::write(root.join("src/main"), "main").unwrap();
    let built = platform.dvm(root, &["path:.#tool"]).await;
    assert!(built.status.success(), "{built:?}");
    let (request, source) = platform.asked().remove(0);
    let from = request.source.unwrap();
    assert_eq!((from.commit, from.dirty), (None, false));
    assert!(from.modified > 0);
    assert_eq!(
        sent(&source),
        files(&[
            ("flake.nix", 0o644, "{}"),
            ("src/empty", 0o755, ""),
            ("src/main", 0o644, "main"),
        ])
    );
}
