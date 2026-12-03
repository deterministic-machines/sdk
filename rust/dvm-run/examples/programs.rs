//! A sandbox that is one run of a program. Needs dvm.run: DVM_API_KEY.

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;

    // docs:start program
    let sandbox = client
        .create_sandbox("alpine:3.20")
        .command(["sh", "-c", "echo out; echo err >&2; exit 3"])
        .name("exits-three")
        .cpus(2)
        .memory_mib(2048)
        .seed(7)
        .await?;
    println!("{}", sandbox.wait().await?);
    let output = sandbox.output().await?;
    println!("{:?}", String::from_utf8_lossy(output.stdout.bytes()));
    println!("{:?}", String::from_utf8_lossy(output.stderr.bytes()));
    println!("{}", sandbox.state().await?.kind());
    // docs:end program

    // docs:start entrypoint
    let sandbox = client
        .create_sandbox("alpine:3.20")
        .entrypoint("sh")
        .command(["-c", "uname -a"])
        .await?;
    sandbox.wait().await?;
    print!(
        "{}",
        String::from_utf8_lossy(sandbox.output().await?.stdout.bytes())
    );
    // docs:end entrypoint

    // docs:start lifecycle
    let sandbox = client
        .create_sandbox("alpine:3.20")
        .command(["sh", "-c", "while :; do :; done"])
        .await?;
    sandbox.pause().await?;
    println!("{}", sandbox.state().await?.kind());
    sandbox.resume().await?;

    let elsewhere = client.connect_sandbox(sandbox.id()).await?;
    elsewhere.stop().await?;
    println!("{}", sandbox.state().await?.kind());
    // docs:end lifecycle
    Ok(())
}
