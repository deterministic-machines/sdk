//! Inspecting a finished run: seek, step, read files there. Needs dvm.run:
//! DVM_API_KEY.

use dvm_run::api::{SyscallName, WatchPoint};

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;

    // docs:start run
    let sandbox = client.create_sandbox("alpine:3.20").await?;
    sandbox
        .scope(async |sandbox| {
            sandbox
                .run("echo first > /tmp/state; echo second > /tmp/state")
                .await?;
            Ok(())
        })
        .await?;
    // docs:end run

    // docs:start seek
    let end = sandbox.seek_end().await?;
    println!(
        "{} {} {:?} {:?}",
        end.thread(),
        end.event(),
        end.ns(),
        end.at()
    );
    println!(
        "{:?}",
        String::from_utf8_lossy(&end.read_file("/tmp/state").await?)
    );
    // docs:end seek

    // docs:start files
    for entry in end.list_dir("/tmp").await? {
        println!("{} {:?}", entry.name, entry.kind);
    }
    let status = end.stat("/tmp/state").await?;
    println!(
        "{:?} {} {:o} {:?}",
        status.kind, status.size, status.mode, status.mtime
    );
    // docs:end files

    // docs:start step
    let execve = SyscallName::try_from("execve".to_owned()).expect("a syscall's name");
    let mut point = Some(
        sandbox
            .seek_at_ns(0)
            .watch(WatchPoint::FileSyscalls)
            .watch(WatchPoint::NamedSyscall { name: execve })
            .await?,
    );
    let mut marks = Vec::new();
    while let Some(here) = point.take() {
        println!("{} {} {:?}", here.thread(), here.event(), here.at());
        marks.push((here.thread(), here.event()));
        if marks.len() < 20 {
            point = here.step().await?;
        }
    }
    // docs:end step

    // docs:start back
    let (thread, event) = *marks.last().expect("a stop");
    let again = sandbox.seek_event(thread, event).await?;
    println!("{:?}", again.at());
    // docs:end back
    Ok(())
}
