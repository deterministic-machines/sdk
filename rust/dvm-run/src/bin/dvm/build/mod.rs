use std::fs::File;
use std::io::{self, Seek, Write};
use std::path::PathBuf;
use std::time::Duration;

use dvm_run::api::{Build, BuildArtifact, BuildState, Capacity, EarlierBuild, NewBuild};
use dvm_run::{Client, Error};
use sha2::{Digest, Sha256};

use super::Result;

mod outputs;
mod source;

use outputs::{Archive, Links};

#[derive(clap::Args)]
pub struct Options {
    /// A flake's package: `.#package` or `./directory#package` of a checkout,
    /// or `github:owner/repo/<commit>#package`. Without `#package`, the
    /// flake's default.
    #[arg(default_value = ".")]
    installable: String,
    /// Where to link to the package. Its other outputs are linked to beside
    /// it, as `result-dev`.
    #[arg(long, short, value_name = "PATH", default_value = "result")]
    out: PathBuf,
    /// Save the outputs as one .tar.gz here instead.
    #[arg(long, value_name = "FILE", conflicts_with = "out")]
    archive: Option<PathBuf>,
    /// Use nothing your earlier builds made or saved, and fail if the last
    /// one of the same derivation made other bytes.
    #[arg(long)]
    rebuild: bool,
    #[arg(long, default_value_t = 2)]
    cpus: u32,
    #[arg(long, value_name = "MIB", default_value_t = 4096)]
    memory: u64,
}

enum Destination {
    Archive(Archive),
    Links(Links),
}

pub async fn build(
    client: impl FnOnce() -> dvm_run::Result<Client>,
    options: Options,
) -> Result<u8> {
    let source::Resolved { installable, tree } = source::resolve(&options.installable)?;
    let destination = match options.archive {
        Some(path) => Destination::Archive(Archive::at(path)?),
        None => Destination::Links(Links::at(&options.out)?),
    };
    let (source, bytes) = match tree {
        Some(tree) => {
            let (source, bytes) = tree.pack()?;
            (Some(source), bytes)
        }
        None => (None, Vec::new()),
    };
    let client = client()?;
    let request = NewBuild {
        installable,
        source,
        rebuild: options.rebuild,
        capacity: Capacity {
            cpus: options.cpus,
            memory_mib: options.memory,
        },
    };
    let queued = client.create_build(&request, bytes).await?;
    eprintln!("Build {}: {}/build/{0}", queued.id, client.api_url());

    // Once listened for, a signal no longer ends the process by itself.
    tokio::select! {
        finished = finish(&client, &queued, destination, options.rebuild) => finished.map(|()| 0),
        code = asked_to_end() => {
            let code = code?;
            let build = client.stop_build(queued.id).await?;
            match build.state {
                BuildState::Stopped => eprintln!("Stopped build {}.", build.id),
                state => eprintln!(
                    "Build {} is {}, but its outputs aren't saved.",
                    build.id,
                    state.kind()
                ),
            }
            Ok(code)
        }
    }
}

/// Follows the build to its end, and saves its outputs.
async fn finish(
    client: &Client,
    queued: &Build,
    destination: Destination,
    rebuild: bool,
) -> Result<()> {
    let ended = follow(client, queued).await?;
    match &ended.state {
        BuildState::Succeeded => (),
        BuildState::Failed { reason } => return Err(format!("the build failed: {reason}").into()),
        state => return Err(format!("build {} is {}", ended.id, state.kind()).into()),
    }
    let artifact = ended
        .artifact
        .as_ref()
        .ok_or("dvm.run has no artifact of this build")?;
    match destination {
        Destination::Archive(archive) => {
            let mut staged = archive.staged()?;
            save(client, &ended, artifact, staged.as_file_mut()).await?;
            println!("{}", archive.publish(staged)?.display());
        }
        Destination::Links(links) => {
            links.check_all(&ended.outputs)?;
            let mut archive = tempfile::tempfile()?;
            save(client, &ended, artifact, &mut archive).await?;
            archive.rewind()?;
            for path in links.install(archive, &ended.outputs)? {
                println!("{}", path.display());
            }
        }
    }
    report(&ended);
    if rebuild {
        match ended.earlier {
            None => eprintln!("No earlier build made this derivation."),
            Some(EarlierBuild { id, same: true }) => eprintln!("Build {id} made the same bytes."),
            Some(EarlierBuild { id, same: false }) => {
                return Err(format!("build {id} made other bytes of the same derivation").into());
            }
        }
    }
    Ok(())
}

fn report(build: &Build) {
    let mut missing: Vec<_> = build.outputs.iter().flat_map(|it| &it.references).collect();
    missing.sort();
    missing.dedup();
    for output in &build.outputs {
        eprintln!("{}: {} {}", output.name, output.path, output.nar_hash);
    }
    if !missing.is_empty() {
        eprintln!("It refers to store paths that aren't in it:");
        for path in missing {
            eprintln!("  {path}");
        }
    }
}

/// Waits for Ctrl-C, or for the signal that `timeout` and CI end a command
/// with, and gives the exit code that a shell expects of it.
async fn asked_to_end() -> io::Result<u8> {
    tokio::select! {
        interrupted = tokio::signal::ctrl_c() => interrupted.map(|()| 130),
        terminated = terminated() => terminated.map(|()| 143),
    }
}

#[cfg(unix)]
async fn terminated() -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    signal(SignalKind::terminate())?.recv().await;
    Ok(())
}

#[cfg(not(unix))]
async fn terminated() -> io::Result<()> {
    std::future::pending().await
}

/// Copies the log to stderr until the build ends, waiting out a lost
/// connection.
async fn follow(client: &Client, queued: &Build) -> Result<Build> {
    const MOST_WAIT: Duration = Duration::from_secs(32);
    let mut offset = 0;
    let mut wait = Duration::from_secs(1);
    loop {
        let part = match client.build_log(queued.id, offset).await {
            Ok(part) => part,
            Err(
                error @ (Error::Network { .. }
                | Error::Refused {
                    status: 502..=504, ..
                }),
            ) if wait <= MOST_WAIT => {
                eprintln!("dvm: {error}; asking again");
                tokio::time::sleep(wait).await;
                wait *= 2;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        wait = Duration::from_secs(1);
        io::stderr().write_all(&part.payload)?;
        offset += part.payload.len() as u64;
        if !part.header.more {
            return Ok(client.build(queued.id, None).await?);
        }
    }
}

async fn save(
    client: &Client,
    build: &Build,
    artifact: &BuildArtifact,
    file: &mut File,
) -> Result<()> {
    let mut hash = Sha256::new();
    let mut download = client.download_build(build.id).await?;
    while let Some(bytes) = download.chunk().await? {
        hash.update(&bytes);
        file.write_all(&bytes)?;
    }
    let received: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if received != artifact.sha256 {
        return Err("the artifact arrived damaged: its SHA-256 differs".into());
    }
    Ok(())
}
