//! A first sandbox: run a command, write a file, stop, and read the file back
//! at the end of the recording. Needs dvm.run: DVM_API_KEY.

// docs:start first
#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;
    let sandbox = client.create_sandbox("python:3.12").await?;
    sandbox
        .scope(async |sandbox| {
            let result = sandbox
                .run(["python", "-c", "print('hello from a sandbox')"])
                .await?;
            print!(
                "{} {}",
                result.exit_code,
                String::from_utf8_lossy(&result.stdout)
            );
            sandbox
                .write_file("/tmp/notes.txt", b"written before the end\n")
                .await?;
            Ok(())
        })
        .await?;

    let point = sandbox.seek_end().await?;
    let notes = point.read_file("/tmp/notes.txt").await?;
    print!("{}", String::from_utf8_lossy(&notes));
    Ok(())
}
// docs:end first
